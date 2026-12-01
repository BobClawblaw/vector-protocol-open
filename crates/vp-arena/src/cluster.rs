//! Local cluster LLM endpoint configuration.
//!
//! Reads `config/cluster.toml` (or `VP_CLUSTER_CONFIG`) and merges an optional
//! `config/cluster.local.toml` over it, so endpoints can be changed without
//! editing the tracked file.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Defaults {
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub request_timeout_s: Option<u64>,
    #[serde(default)]
    pub retries: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Endpoint {
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    /// Sent as `chat_template_kwargs.enable_thinking` when set.
    #[serde(default)]
    pub enable_thinking: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ClusterConfig {
    #[serde(default)]
    pub defaults: Defaults,
    #[serde(default)]
    pub agents: BTreeMap<String, Endpoint>,
}

impl ClusterConfig {
    fn merge(&mut self, over: ClusterConfig) {
        if over.defaults.temperature.is_some() {
            self.defaults.temperature = over.defaults.temperature;
        }
        if over.defaults.max_tokens.is_some() {
            self.defaults.max_tokens = over.defaults.max_tokens;
        }
        if over.defaults.request_timeout_s.is_some() {
            self.defaults.request_timeout_s = over.defaults.request_timeout_s;
        }
        if over.defaults.retries.is_some() {
            self.defaults.retries = over.defaults.retries;
        }
        for (k, v) in over.agents {
            self.agents.insert(k, v);
        }
    }

    pub fn load() -> Result<ClusterConfig, String> {
        let base = std::env::var("VP_CLUSTER_CONFIG").unwrap_or_else(|_| {
            let rel = std::path::PathBuf::from("config/cluster.toml");
            if rel.is_file() {
                return rel.to_string_lossy().to_string();
            }
            if let Ok(exe) = std::env::current_exe()
                && let Some(dir) = exe.parent()
            {
                for candidate in [
                    dir.join("config/cluster.toml"),
                    dir.parent()
                        .map(|p| p.join("Resources/config/cluster.toml"))
                        .unwrap_or_default(),
                ] {
                    if candidate.is_file() {
                        return candidate.to_string_lossy().to_string();
                    }
                }
            }
            rel.to_string_lossy().to_string()
        });
        let mut cfg: ClusterConfig = read(&base)?;
        let local = Path::new("config/cluster.local.toml");
        if local.is_file() {
            cfg.merge(read(&local.to_string_lossy())?);
        } else if let Some(parent) = Path::new(&base).parent() {
            let sibling_local = parent.join("cluster.local.toml");
            if sibling_local.is_file() {
                cfg.merge(read(&sibling_local.to_string_lossy())?);
            }
        }
        Ok(cfg)
    }

    pub fn endpoint(&self, name: &str) -> Option<&Endpoint> {
        self.agents.get(name)
    }
}

fn read(path: &str) -> Result<ClusterConfig, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {path}: {e}"))?;
    toml::from_str(&text).map_err(|e| format!("{path}: {e}"))
}
