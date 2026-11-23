//! `GET /ai/presets` — the static table of vendor presets the admin console
//! prefills the Add provider dialog from. Single source of truth for
//! endpoints, wire API support and discovery support.
//!
//! Facts were checked against each vendor's official documentation on
//! 2026-11-15 (URL per entry in `docs_url`). Where a fact could not be
//! confirmed it is marked conservatively (`chat_completions` only, or
//! `supports_discovery: false`) and the uncertainty is noted next to the
//! entry. Nothing here is a credential.

use axum::Json;
use serde_json::{json, Value as JsonValue};

use super::auth::AdminPrincipal;

/// How the provider authenticates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPolicy {
    Required,
    Optional,
    None,
}

impl KeyPolicy {
    fn as_str(self) -> &'static str {
        match self {
            KeyPolicy::Required => "required",
            KeyPolicy::Optional => "optional",
            KeyPolicy::None => "none",
        }
    }
}

const CHAT: &str = "chat_completions";
const RESPONSES: &str = "responses";
const ANTHROPIC: &str = "anthropic_messages";

pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub kind: &'static str,
    pub endpoint: Option<&'static str>,
    pub endpoint_hint: Option<&'static str>,
    pub wire_api: &'static str,
    pub wire_api_choices: &'static [&'static str],
    pub api_key: KeyPolicy,
    pub supports_discovery: bool,
    pub docs_url: &'static str,
    pub suggested_code: &'static str,
}

impl Preset {
    fn json(&self) -> JsonValue {
        json!({
            "id": self.id,
            "label": self.label,
            "description": self.description,
            "kind": self.kind,
            "endpoint": self.endpoint,
            "endpoint_hint": self.endpoint_hint,
            "wire_api": self.wire_api,
            "wire_api_choices": self.wire_api_choices,
            "api_key": self.api_key.as_str(),
            "supports_discovery": self.supports_discovery,
            "docs_url": self.docs_url,
            "suggested_code": self.suggested_code,
        })
    }
}

/// Default wire API is `chat_completions` for every preset: it is the path
/// already exercised in production. `responses` is offered where the vendor
/// documents it; the admin opts in per provider.
pub static PRESETS: &[Preset] = &[
    Preset {
        id: "openai",
        label: "OpenAI",
        description: "OpenAI API. Chat Completions or the Responses API.",
        kind: "openai",
        endpoint: Some("https://api.openai.com/v1"),
        endpoint_hint: None,
        wire_api: CHAT,
        wire_api_choices: &[CHAT, RESPONSES],
        api_key: KeyPolicy::Required,
        supports_discovery: true,
        // GET /v1/models, Bearer, {object:"list",data:[{id,created,owned_by}]}.
        docs_url: "https://developers.openai.com/api/reference/resources/models/methods/list",
        suggested_code: "openai",
    },
    Preset {
        id: "anthropic",
        label: "Anthropic (Claude)",
        description: "Claude through the native Messages API (recommended) or Anthropic's \
                      OpenAI-compatible layer, which Anthropic documents as a testing aid.",
        kind: "openai",
        endpoint: Some("https://api.anthropic.com/v1"),
        endpoint_hint: None,
        wire_api: CHAT,
        // The compatibility layer documents only /chat/completions; the native
        // Messages API is the production path.
        wire_api_choices: &[CHAT, ANTHROPIC],
        api_key: KeyPolicy::Required,
        // Models are listed through the native GET /v1/models (x-api-key +
        // anthropic-version), which discovery uses for api.anthropic.com.
        supports_discovery: true,
        docs_url: "https://platform.claude.com/docs/en/api/openai-sdk",
        suggested_code: "anthropic",
    },
    Preset {
        id: "openrouter",
        label: "OpenRouter",
        description: "OpenRouter's unified API for many vendors' models.",
        kind: "openai",
        endpoint: Some("https://openrouter.ai/api/v1"),
        endpoint_hint: None,
        wire_api: CHAT,
        // Documented as a stateless drop-in for the Responses API.
        wire_api_choices: &[CHAT, RESPONSES],
        api_key: KeyPolicy::Required,
        supports_discovery: true,
        docs_url: "https://openrouter.ai/docs/api/reference/responses/overview",
        suggested_code: "openrouter",
    },
    Preset {
        id: "azure-openai",
        label: "Azure OpenAI",
        description: "Azure OpenAI v1 API. The model name is your deployment name.",
        kind: "azure_openai",
        endpoint: None,
        endpoint_hint: Some("https://<resource>.openai.azure.com/openai/v1"),
        wire_api: CHAT,
        wire_api_choices: &[CHAT, RESPONSES],
        api_key: KeyPolicy::Required,
        // GET /openai/v1/models lists base models, not your deployments, and
        // deployments cannot be listed on the data plane, so the preset does
        // not offer discovery (the model field is a deployment name).
        supports_discovery: false,
        docs_url: "https://learn.microsoft.com/en-us/azure/foundry/openai/api-version-lifecycle",
        suggested_code: "azure-openai",
    },
    Preset {
        id: "google-gemini",
        label: "Google Gemini",
        description: "Gemini through Google's OpenAI-compatible endpoint. Chat Completions only.",
        kind: "openai",
        endpoint: Some("https://generativelanguage.googleapis.com/v1beta/openai"),
        endpoint_hint: None,
        wire_api: CHAT,
        // The compatibility page does not mention the Responses API.
        wire_api_choices: &[CHAT],
        api_key: KeyPolicy::Required,
        // /models is listed on the compatibility page; the raw JSON shape is
        // not shown there (the normaliser accepts the OpenAI shape and strips
        // a `models/` id prefix).
        supports_discovery: true,
        docs_url: "https://aistudio.google.com/docs/openai",
        suggested_code: "google-gemini",
    },
    Preset {
        id: "groq",
        label: "Groq",
        description: "Groq's OpenAI-compatible API. Chat Completions or the Responses API.",
        kind: "openai",
        endpoint: Some("https://api.groq.com/openai/v1"),
        endpoint_hint: None,
        wire_api: CHAT,
        wire_api_choices: &[CHAT, RESPONSES],
        api_key: KeyPolicy::Required,
        supports_discovery: true,
        docs_url: "https://console.groq.com/docs/openai",
        suggested_code: "groq",
    },
    Preset {
        id: "mistral",
        label: "Mistral AI",
        description: "Mistral's API. Chat Completions only.",
        kind: "openai",
        endpoint: Some("https://api.mistral.ai/v1"),
        endpoint_hint: None,
        wire_api: CHAT,
        // Mistral's own stateless /v1/responses is not documented as
        // OpenAI-compatible, so it is not offered.
        wire_api_choices: &[CHAT],
        api_key: KeyPolicy::Required,
        supports_discovery: true,
        docs_url: "https://docs.mistral.ai/api/endpoint/models",
        suggested_code: "mistral",
    },
    Preset {
        id: "deepseek",
        label: "DeepSeek",
        description: "DeepSeek's OpenAI-format API. Chat Completions only.",
        kind: "openai",
        endpoint: Some("https://api.deepseek.com"),
        endpoint_hint: None,
        wire_api: CHAT,
        wire_api_choices: &[CHAT],
        api_key: KeyPolicy::Required,
        supports_discovery: true,
        docs_url: "https://api-docs.deepseek.com/api/list-models",
        suggested_code: "deepseek",
    },
    Preset {
        id: "xai",
        label: "xAI (Grok)",
        description: "xAI's API. Chat Completions or the Responses API.",
        kind: "openai",
        endpoint: Some("https://api.x.ai/v1"),
        endpoint_hint: None,
        wire_api: CHAT,
        wire_api_choices: &[CHAT, RESPONSES],
        api_key: KeyPolicy::Required,
        supports_discovery: true,
        docs_url: "https://docs.x.ai/developers/rest-api-reference/inference/models",
        suggested_code: "xai",
    },
    Preset {
        id: "together",
        label: "Together AI",
        description: "Together's OpenAI-compatible API. Chat Completions or the Responses API.",
        kind: "openai",
        endpoint: Some("https://api.together.ai/v1"),
        endpoint_hint: None,
        wire_api: CHAT,
        wire_api_choices: &[CHAT, RESPONSES],
        api_key: KeyPolicy::Required,
        // The /v1/models JSON shape is not shown in the fetched docs; the
        // normaliser accepts both a bare array and {data:[...]}.
        supports_discovery: true,
        docs_url: "https://docs.together.ai/docs/inference/responses-api",
        suggested_code: "together",
    },
    Preset {
        id: "ollama",
        label: "Ollama (local)",
        description: "A local Ollama server. Responses API needs Ollama 0.13.3 or newer.",
        kind: "openai",
        endpoint: Some("http://host.docker.internal:11434/v1"),
        endpoint_hint: None,
        wire_api: CHAT,
        wire_api_choices: &[CHAT, RESPONSES],
        api_key: KeyPolicy::None,
        supports_discovery: true,
        docs_url: "https://docs.ollama.com/api/openai-compatibility",
        suggested_code: "ollama",
    },
    Preset {
        id: "lm-studio",
        label: "LM Studio (local)",
        description: "A local LM Studio server. A token is needed only when server \
                      authentication is switched on.",
        kind: "openai",
        endpoint: Some("http://host.docker.internal:1234/v1"),
        endpoint_hint: None,
        wire_api: CHAT,
        wire_api_choices: &[CHAT, RESPONSES],
        // Contract text says `none`; LM Studio 0.4+ can require a token, so
        // the key is optional rather than hidden.
        api_key: KeyPolicy::Optional,
        supports_discovery: true,
        docs_url: "https://lmstudio.ai/docs/developer/openai-compat",
        suggested_code: "lm-studio",
    },
    Preset {
        id: "custom-openai-compatible",
        label: "Custom OpenAI-compatible",
        description: "Any server that speaks the OpenAI API (vLLM, LiteLLM, a gateway).",
        kind: "openai",
        endpoint: None,
        endpoint_hint: Some("https://host.example.com/v1"),
        wire_api: CHAT,
        wire_api_choices: &[CHAT, RESPONSES],
        api_key: KeyPolicy::Required,
        supports_discovery: true,
        docs_url: "https://platform.openai.com/docs/api-reference/introduction",
        suggested_code: "custom",
    },
    Preset {
        id: "mock",
        label: "Mock (no network)",
        description: "Scripted offline model for development and tests.",
        kind: "mock",
        endpoint: None,
        endpoint_hint: None,
        wire_api: CHAT,
        wire_api_choices: &[CHAT],
        api_key: KeyPolicy::None,
        supports_discovery: false,
        docs_url: "https://docs.rs/dsir/0.1.1/dsir/",
        suggested_code: "mock",
    },
];

/// The preset with this id, if any.
pub fn find(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|preset| preset.id == id)
}

/// `GET /ai/presets`
pub async fn list(_admin: AdminPrincipal) -> Json<JsonValue> {
    Json(json!({ "items": PRESETS.iter().map(Preset::json).collect::<Vec<_>>() }))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::admin::providers::validate_endpoint;

    #[test]
    fn ids_and_codes_are_unique_and_well_formed() {
        let mut ids = HashSet::new();
        let mut codes = HashSet::new();
        for preset in PRESETS {
            assert!(ids.insert(preset.id), "duplicate id {}", preset.id);
            assert!(
                codes.insert(preset.suggested_code),
                "duplicate code {}",
                preset.suggested_code
            );
            assert!(crate::admin::validate::require_code(preset.suggested_code).is_ok());
            assert!(!preset.label.trim().is_empty());
            assert!(!preset.description.trim().is_empty());
        }
    }

    #[test]
    fn contract_presets_are_all_present() {
        for id in [
            "openai",
            "anthropic",
            "openrouter",
            "azure-openai",
            "google-gemini",
            "groq",
            "mistral",
            "deepseek",
            "xai",
            "together",
            "ollama",
            "lm-studio",
            "custom-openai-compatible",
            "mock",
        ] {
            assert!(find(id).is_some(), "{id}");
        }
    }

    #[test]
    fn every_preset_endpoint_passes_the_endpoint_rules() {
        for preset in PRESETS {
            if let Some(endpoint) = preset.endpoint {
                assert!(
                    validate_endpoint(endpoint).is_ok(),
                    "{}: {endpoint}",
                    preset.id
                );
            }
            if let Some(hint) = preset.endpoint_hint {
                assert!(preset.endpoint.is_none(), "{}", preset.id);
                assert!(hint.starts_with("https://"), "{}", preset.id);
            }
            // The admin must be able to end up with an endpoint.
            if preset.kind == "azure_openai" || preset.id == "custom-openai-compatible" {
                assert!(preset.endpoint.is_none() && preset.endpoint_hint.is_some());
            }
            assert!(preset.docs_url.starts_with("https://"), "{}", preset.id);
        }
    }

    #[test]
    fn local_presets_use_the_allowed_local_hosts_without_a_required_key() {
        for id in ["ollama", "lm-studio"] {
            let preset = find(id).unwrap();
            let endpoint = preset.endpoint.unwrap();
            assert!(endpoint.starts_with("http://host.docker.internal:"));
            assert_ne!(preset.api_key, KeyPolicy::Required, "{id}");
        }
        assert_eq!(find("ollama").unwrap().api_key, KeyPolicy::None);
    }

    #[test]
    fn wire_api_choices_are_consistent_with_the_kind() {
        for preset in PRESETS {
            assert!(
                preset.wire_api_choices.contains(&preset.wire_api),
                "{}",
                preset.id
            );
            for wire in preset.wire_api_choices {
                assert!([CHAT, RESPONSES, ANTHROPIC].contains(wire), "{}", preset.id);
            }
            assert!(["openai", "azure_openai", "mock"].contains(&preset.kind));
            if preset.kind == "mock" {
                assert_eq!(preset.wire_api_choices, &[CHAT]);
            }
        }
        // Vendors without a documented OpenAI Responses API stay chat-only.
        assert_eq!(
            find("anthropic").unwrap().wire_api_choices,
            &[CHAT, ANTHROPIC]
        );
        for id in ["google-gemini", "mistral", "deepseek"] {
            assert_eq!(find(id).unwrap().wire_api_choices, &[CHAT], "{id}");
        }
        for id in [
            "openai",
            "azure-openai",
            "openrouter",
            "groq",
            "xai",
            "together",
        ] {
            assert!(
                find(id).unwrap().wire_api_choices.contains(&RESPONSES),
                "{id}"
            );
        }
    }

    #[test]
    fn discovery_flags_are_conservative() {
        assert!(!find("mock").unwrap().supports_discovery);
        // Azure's /models lists base models, not deployments.
        assert!(!find("azure-openai").unwrap().supports_discovery);
        assert!(find("openai").unwrap().supports_discovery);
    }

    #[test]
    fn presets_leak_no_secrets_and_serialise_to_the_contract_shape() {
        let rendered = JsonValue::Array(PRESETS.iter().map(Preset::json).collect());
        let text = rendered.to_string();
        for needle in ["sk-", "Bearer ", "secret", "password", "x-api-key"] {
            assert!(!text.contains(needle), "{needle}");
        }
        let first = &rendered[0];
        for key in [
            "id",
            "label",
            "description",
            "kind",
            "endpoint",
            "endpoint_hint",
            "wire_api",
            "wire_api_choices",
            "api_key",
            "supports_discovery",
            "docs_url",
            "suggested_code",
        ] {
            assert!(first.get(key).is_some(), "{key}");
        }
        assert_eq!(first["api_key"], "required");
    }
}
