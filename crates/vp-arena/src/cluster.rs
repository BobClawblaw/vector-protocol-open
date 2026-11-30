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
        let base = std::env::var("VP_CLUSTER_CONFIG")
            .unwrap_or_else(|_| "config/cluster.toml".to_string());
        let mut cfg: ClusterConfig = read(&base)?;
        let local = "config/cluster.local.toml";
        if Path::new(local).is_file() {
            cfg.merge(read(local)?);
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
