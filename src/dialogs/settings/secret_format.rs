pub(super) fn mask_secret(secret: &str) -> String {
    if secret.is_empty() {
        return String::new();
    }
    if secret.chars().count() <= 4 {
        return "••••".to_string();
    }
    let suffix: String = secret
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("••••{suffix}")
}

pub(super) fn format_deepl_key(secret: &str) -> String {
    let tier = crate::translation::DeepLApiTier::from_api_key(secret);
    format!("[{}] {}", tier.display_name(), mask_secret(secret))
}

#[cfg(test)]
#[path = "../../../tests/unit/dialogs/settings/secret_format.rs"]
mod tests;
