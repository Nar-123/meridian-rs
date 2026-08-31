// serde derives unused here — credentials are runtime-only

/// LLM credentials from env vars or config
#[derive(Debug, Clone)]
pub struct LlmCredentials {
    pub base_url: String,
    pub api_key: String,
}

/// An env var that's set to an empty string still returns `Ok("")` from
/// `std::env::var`, not `Err` — the `.env.example` template ships
/// `LLM_API_KEY=` blank by default (meant to be optional), and that empty-but-
/// present value used to win the `.or_else` fallback below outright, so the
/// client sent `Authorization: Bearer ` (empty) and OpenRouter rejected every
/// request with "Missing Authentication header" — even though a perfectly
/// valid OPENROUTER_API_KEY was sitting right there unused.
fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

impl LlmCredentials {
    pub fn from_env_or_config(base_url: Option<&str>, api_key: Option<&str>) -> Self {
        let base_url = non_empty_env("LLM_BASE_URL")
            .or_else(|| base_url.map(String::from))
            .unwrap_or_else(|| "https://openrouter.ai/api/v1".to_string());

        let api_key = non_empty_env("LLM_API_KEY")
            .or_else(|| non_empty_env("OPENROUTER_API_KEY"))
            .or_else(|| api_key.map(String::from))
            .unwrap_or_default();

        Self { base_url, api_key }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    const ENV_KEYS: &[&str] = &["LLM_BASE_URL", "LLM_API_KEY", "OPENROUTER_API_KEY"];

    struct EnvGuard {
        saved: Vec<(&'static str, Option<String>)>,
    }

    impl EnvGuard {
        fn clear(keys: &'static [&'static str]) -> Self {
            let saved = keys
                .iter()
                .map(|key| (*key, std::env::var(key).ok()))
                .collect::<Vec<_>>();
            for key in keys {
                std::env::remove_var(key);
            }
            Self { saved }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (key, value) in &self.saved {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
    }

    #[test]
    fn falls_back_to_openrouter_key_when_llm_api_key_is_present_but_empty() {
        // The exact regression: .env.example ships `LLM_API_KEY=` blank, and a
        // real OPENROUTER_API_KEY sitting right next to it used to be ignored
        // because Ok("") beat the .or_else fallback.
        let _lock = ENV_LOCK.lock().expect("env test lock");
        let _env = EnvGuard::clear(ENV_KEYS);
        std::env::set_var("LLM_API_KEY", "");
        std::env::set_var("OPENROUTER_API_KEY", "sk-or-v1-real-key");

        let creds = LlmCredentials::from_env_or_config(None, None);
        assert_eq!(creds.api_key, "sk-or-v1-real-key");
    }

    #[test]
    fn prefers_llm_api_key_when_it_actually_has_a_value() {
        let _lock = ENV_LOCK.lock().expect("env test lock");
        let _env = EnvGuard::clear(ENV_KEYS);
        std::env::set_var("LLM_API_KEY", "generic-key");
        std::env::set_var("OPENROUTER_API_KEY", "sk-or-v1-real-key");

        let creds = LlmCredentials::from_env_or_config(None, None);
        assert_eq!(creds.api_key, "generic-key");
    }

    #[test]
    fn falls_back_to_config_api_key_when_both_env_vars_are_empty_or_absent() {
        let _lock = ENV_LOCK.lock().expect("env test lock");
        let _env = EnvGuard::clear(ENV_KEYS);
        std::env::set_var("LLM_API_KEY", "");

        let creds = LlmCredentials::from_env_or_config(None, Some("config-key"));
        assert_eq!(creds.api_key, "config-key");
    }

    #[test]
    fn empty_llm_base_url_falls_back_instead_of_winning_blank() {
        let _lock = ENV_LOCK.lock().expect("env test lock");
        let _env = EnvGuard::clear(ENV_KEYS);
        std::env::set_var("LLM_BASE_URL", "");

        let creds = LlmCredentials::from_env_or_config(Some("https://config.example/v1"), None);
        assert_eq!(creds.base_url, "https://config.example/v1");
    }
}
