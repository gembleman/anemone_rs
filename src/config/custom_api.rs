use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomApiConfig {
    #[serde(default = "default_name")]
    pub name: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_auth_header")]
    pub auth_header: String,
    #[serde(default = "default_auth_scheme")]
    pub auth_scheme: String,
    #[serde(default = "default_headers")]
    pub headers: String,
    #[serde(default = "default_request_template")]
    pub request_template: String,
    #[serde(default = "default_response_path")]
    pub response_path: String,
}

fn default_name() -> String {
    "Custom".to_string()
}

fn default_auth_header() -> String {
    "Authorization".to_string()
}

fn default_auth_scheme() -> String {
    "Bearer".to_string()
}

fn default_request_template() -> String {
    r#"{"text":"{text}","source":"{source}","target":"{target}"}"#.to_string()
}

fn default_headers() -> String {
    "{}".to_string()
}

fn default_response_path() -> String {
    "translatedText".to_string()
}

impl Default for CustomApiConfig {
    fn default() -> Self {
        Self {
            name: default_name(),
            url: String::new(),
            api_key: String::new(),
            auth_header: default_auth_header(),
            auth_scheme: default_auth_scheme(),
            headers: default_headers(),
            request_template: default_request_template(),
            response_path: default_response_path(),
        }
    }
}

impl CustomApiConfig {
    pub(super) fn is_default(&self) -> bool {
        self == &Self::default()
    }
}
