use crate::config::LlmConfig;
use crate::macros::{ControlMode, MacroAction};
use crate::vision::VisionMode;
use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Клиент HTTP Keep-Alive для локального `llama-server` (OpenAI-совместимый API + GBNF).
#[derive(Clone)]
pub struct LlmClient {
    http: Client,
    cfg: LlmConfig,
    endpoint: String,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<Message<'a>>,
    max_tokens: u32,
    temperature: f32,
    /// Расширение llama-server: переиспользование KV-кэша системного промпта
    cache_prompt: bool,
    /// Расширение llama-server: жёсткая GBNF-грамматика на уровне сэмплера
    #[serde(skip_serializing_if = "Option::is_none")]
    grammar: Option<&'a str>,
}

#[derive(Serialize)]
struct Message<'a> {
    role: &'a str,
    content: MessageContent<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum MessageContent<'a> {
    Text(&'a str),
    Parts(Vec<ContentPart>),
}

#[derive(Serialize)]
#[serde(tag = "type")]
enum ContentPart {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image_url")]
    ImageUrl { image_url: ImageUrlObj },
}

#[derive(Serialize)]
struct ImageUrlObj {
    url: String,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    content: String,
}

pub struct MotorDecision {
    pub action: MacroAction,
    pub latency: Duration,
    pub raw_token: String,
}

pub struct ConsciousnessOutput {
    pub thought: String,
    pub goal: String,
    pub control_mode: Option<ControlMode>,
    pub vision_mode: Option<VisionMode>,
    pub latency: Duration,
}

const MOTOR_GBNF_GRAMMAR: &str = "root ::= [0-7]";

impl LlmClient {
    pub fn new(cfg: LlmConfig) -> Result<Self> {
        let http = Client::builder()
            .pool_max_idle_per_host(4)
            .tcp_nodelay(true)
            .build()
            .context("Не удалось инициализировать HTTP-клиент reqwest")?;

        let endpoint = format!(
            "{}/v1/chat/completions",
            cfg.base_url.trim_end_matches('/')
        );

        Ok(Self {
            http,
            cfg,
            endpoint,
        })
    }

    /// Быстрый контур «Моторика»: кадр + цель + 3 последних действия -> ровно 1 токен `[0-7]`.
    pub async fn query_motor(
        &self,
        system_prompt: &str,
        current_goal: &str,
        last_actions: &[MacroAction],
        base64_jpeg: &str,
    ) -> Result<MotorDecision> {
        let start = Instant::now();

        let actions_str = if last_actions.is_empty() {
            "нет".to_string()
        } else {
            last_actions
                .iter()
                .map(|a| a.code_str())
                .collect::<Vec<_>>()
                .join(" -> ")
        };

        let user_text = format!(
            "Текущая цель: {}\nПоследние действия: {}\nВыбери 1 цифру (0-7):",
            current_goal, actions_str
        );

        let data_uri = format!("data:image/jpeg;base64,{}", base64_jpeg);

        let body = ChatRequest {
            model: &self.cfg.model,
            messages: vec![
                Message {
                    role: "system",
                    content: MessageContent::Text(system_prompt),
                },
                Message {
                    role: "user",
                    content: MessageContent::Parts(vec![
                        ContentPart::ImageUrl {
                            image_url: ImageUrlObj { url: data_uri },
                        },
                        ContentPart::Text { text: user_text },
                    ]),
                },
            ],
            max_tokens: self.cfg.motor_max_tokens,
            temperature: self.cfg.motor_temperature,
            cache_prompt: true,
            grammar: Some(MOTOR_GBNF_GRAMMAR),
        };

        let resp = self
            .http
            .post(&self.endpoint)
            .timeout(Duration::from_millis(self.cfg.motor_timeout_ms))
            .json(&body)
            .send()
            .await
            .context("Ошибка HTTP-запроса контура Моторики к llama-server")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("llama-server вернул {}: {}", status, err_text));
        }

        let parsed: ChatResponse = resp
            .json()
            .await
            .context("Некорректный JSON-ответ от llama-server (Моторика)")?;

        let raw = parsed
            .choices
            .first()
            .map(|c| c.message.content.trim().to_string())
            .unwrap_or_default();

        let action = raw
            .chars()
            .find_map(MacroAction::from_digit)
            .unwrap_or(MacroAction::Idle);

        Ok(MotorDecision {
            action,
            latency: start.elapsed(),
            raw_token: raw,
        })
    }

    /// Медленный контур «Сознание»: кадр (+ опциональный чёткий кроп субтитров) + дневник мыслей ->
    /// живая мысль + обновление цели.
    pub async fn query_consciousness(
        &self,
        persona_prompt: &str,
        diary: &[String],
        map_hint: Option<&str>,
        base64_jpeg: &str,
        subtitles_base64_jpeg: Option<&str>,
    ) -> Result<ConsciousnessOutput> {
        let start = Instant::now();

        let diary_block = if diary.is_empty() {
            "Дневник пока пуст — ты только начал сессию.".to_string()
        } else {
            diary
                .iter()
                .enumerate()
                .map(|(i, line)| format!("{}. {}", i + 1, line))
                .collect::<Vec<_>>()
                .join("\n")
        };

        let mut user_text = format!("Твои последние мысли:\n{}\n", diary_block);
        if let Some(hint) = map_hint {
            user_text.push_str(&format!("\nПодсказка карты: {}\n", hint));
        }
        if subtitles_base64_jpeg.is_some() {
            user_text.push_str(
                "\nВторое изображение — увеличенная полоса субтитров и звуковых меток внизу экрана.\n",
            );
        }
        user_text.push_str("\nПосмотри на экран и напиши МЫСЛЬ, ЦЕЛЬ и РЕЖИМ.");

        let mut parts = vec![ContentPart::ImageUrl {
            image_url: ImageUrlObj {
                url: format!("data:image/jpeg;base64,{}", base64_jpeg),
            },
        }];

        if let Some(sub_b64) = subtitles_base64_jpeg {
            parts.push(ContentPart::ImageUrl {
                image_url: ImageUrlObj {
                    url: format!("data:image/jpeg;base64,{}", sub_b64),
                },
            });
        }

        parts.push(ContentPart::Text { text: user_text });

        let body = ChatRequest {
            model: &self.cfg.model,
            messages: vec![
                Message {
                    role: "system",
                    content: MessageContent::Text(persona_prompt),
                },
                Message {
                    role: "user",
                    content: MessageContent::Parts(parts),
                },
            ],
            max_tokens: self.cfg.consciousness_max_tokens,
            temperature: self.cfg.consciousness_temperature,
            cache_prompt: true,
            grammar: None,
        };

        let resp = self
            .http
            .post(&self.endpoint)
            .timeout(Duration::from_millis(self.cfg.consciousness_timeout_ms))
            .json(&body)
            .send()
            .await
            .context("Ошибка HTTP-запроса контура Сознания к llama-server")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("llama-server вернул {}: {}", status, err_text));
        }

        let parsed: ChatResponse = resp
            .json()
            .await
            .context("Некорректный JSON-ответ от llama-server (Сознание)")?;

        let content = parsed
            .choices
            .first()
            .map(|c| c.message.content.trim().to_string())
            .unwrap_or_default();

        Ok(parse_consciousness_reply(&content, start.elapsed()))
    }
}

fn parse_consciousness_reply(raw: &str, latency: Duration) -> ConsciousnessOutput {
    let mut thought = String::new();
    let mut goal = String::new();
    let mut control_mode = None;
    let mut vision_mode = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        let upper = trimmed.to_uppercase();
        if upper.starts_with("МЫСЛЬ:") {
            thought = trimmed
                .split_once(':')
                .map(|x| x.1.trim())
                .unwrap_or("")
                .to_string();
        } else if upper.starts_with("ЦЕЛЬ:") {
            goal = trimmed
                .split_once(':')
                .map(|x| x.1.trim())
                .unwrap_or("")
                .to_string();
        } else if upper.starts_with("РЕЖИМ:") {
            let val = trimmed
                .split_once(':')
                .map(|x| x.1.trim().to_lowercase())
                .unwrap_or_default();
            if val.contains("авто") || val.contains("машин") {
                control_mode = Some(ControlMode::InVehicle);
                vision_mode = Some(VisionMode::Standard);
            } else if val.contains("охот") || val.contains("прицел") {
                control_mode = Some(ControlMode::OnFoot);
                vision_mode = Some(VisionMode::HuntZoom);
            } else if val.contains("пешк") {
                control_mode = Some(ControlMode::OnFoot);
                vision_mode = Some(VisionMode::Standard);
            }
        }
    }

    if thought.is_empty() {
        thought = raw
            .lines()
            .next()
            .unwrap_or("Осматриваюсь вокруг.")
            .trim()
            .to_string();
    }
    if goal.is_empty() {
        goal = "спокойно двигаться вперёд и осматривать окружение".to_string();
    }

    ConsciousnessOutput {
        thought,
        goal,
        control_mode,
        vision_mode,
        latency,
    }
}
