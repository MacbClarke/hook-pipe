use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Config {
    pub server: ServerConfig,
    pub inlets: Vec<InletConfig>,
    pub outlets: Vec<OutletConfig>,
    pub routes: HashMap<String, Vec<String>>,
    #[serde(default = "default_retry_config")]
    pub retry: RetryConfig,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct InletConfig {
    pub name: String,
    #[serde(rename = "type")]
    pub inlet_type: InletType,
    pub path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_string_or_vec",
        alias = "allowed_repositories"
    )]
    pub repositories: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_string_or_vec",
        alias = "workflow_actions",
        alias = "allowed_workflow_run_actions"
    )]
    pub workflow_run_actions: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_string_or_vec",
        alias = "allowed_containers"
    )]
    pub containers: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore_no_updates: Option<bool>,
}

/// 自定义反序列化函数，支持单一字符串或字符串数组
fn deserialize_string_or_vec<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrVec {
        Single(String),
        Multiple(Vec<String>),
    }

    match Option::<StringOrVec>::deserialize(deserializer)? {
        None => Ok(None),
        Some(StringOrVec::Single(s)) => {
            let s = s.trim();
            if s.is_empty() {
                Ok(None)
            } else {
                Ok(Some(vec![s.to_string()]))
            }
        }
        Some(StringOrVec::Multiple(vec)) => {
            let filtered: Vec<String> = vec
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if filtered.is_empty() {
                Ok(None)
            } else {
                Ok(Some(filtered))
            }
        }
    }
}

impl InletConfig {
    /// 检查指定仓库是否被该 inlet 允许
    /// 如果未配置 repositories 或列表为空，则默认允许所有仓库
    pub fn is_repo_allowed(&self, repo_full_name: &str, repo_name: &str) -> bool {
        match &self.repositories {
            Some(allowed_list) if !allowed_list.is_empty() => allowed_list
                .iter()
                .any(|pattern| Self::matches_repo(pattern, repo_full_name, repo_name)),
            _ => true,
        }
    }

    /// 匹配仓库规则
    /// 支持以下格式：
    /// - "owner/repo": 精确匹配 full_name（大小写不敏感）
    /// - "repo": 匹配 name 或 full_name（大小写不敏感）
    /// - "owner/*": 匹配指定组织/用户下的所有仓库
    /// - "*": 匹配所有仓库
    pub fn matches_repo(pattern: &str, repo_full_name: &str, repo_name: &str) -> bool {
        let pattern = pattern.trim();
        if pattern.is_empty() {
            return false;
        }

        if pattern == "*" {
            return true;
        }

        if let Some(prefix) = pattern.strip_suffix("/*") {
            let prefix_with_slash = format!("{}/", prefix);
            return repo_full_name
                .to_lowercase()
                .starts_with(&prefix_with_slash.to_lowercase());
        }

        if pattern.contains('/') {
            repo_full_name.eq_ignore_ascii_case(pattern)
        } else {
            repo_name.eq_ignore_ascii_case(pattern)
                || repo_full_name.eq_ignore_ascii_case(pattern)
        }
    }

    /// 检查 workflow_run 的 action（如 completed, in_progress, requested）是否被允许
    /// 如果未配置 workflow_run_actions 或列表为空，则默认允许所有 action
    pub fn is_workflow_run_action_allowed(&self, action: &str) -> bool {
        match &self.workflow_run_actions {
            Some(actions) if !actions.is_empty() => {
                actions.iter().any(|a| a.eq_ignore_ascii_case(action))
            }
            _ => true,
        }
    }

    /// 检查容器名是否被该 inlet 允许（针对 Watchtower inlet）
    /// 未配置 containers 或列表为空时默认允许所有容器
    pub fn is_container_allowed(&self, container_name: &str) -> bool {
        match &self.containers {
            Some(allowed_list) if !allowed_list.is_empty() => allowed_list
                .iter()
                .any(|pattern| Self::matches_container(pattern, container_name)),
            _ => true,
        }
    }

    /// 匹配容器名称规则（自动忽略前导 `/`）
    /// 支持以下格式：
    /// - `"*"`: 匹配所有容器
    /// - `"prefix*"`: 前缀匹配（大小写不敏感）
    /// - `"*suffix"`: 后缀匹配（大小写不敏感）
    /// - `"name"`: 精确匹配（大小写不敏感）
    pub fn matches_container(pattern: &str, container_name: &str) -> bool {
        let pattern = pattern.trim().trim_start_matches('/');
        let name = container_name.trim().trim_start_matches('/');
        if pattern.is_empty() || name.is_empty() {
            return false;
        }

        if pattern == "*" {
            return true;
        }

        let pattern_lower = pattern.to_lowercase();
        let name_lower = name.to_lowercase();

        if let Some(prefix) = pattern_lower.strip_suffix('*') {
            return name_lower.starts_with(prefix);
        }

        if let Some(suffix) = pattern_lower.strip_prefix('*') {
            return name_lower.ends_with(suffix);
        }

        name_lower == pattern_lower
    }

    /// 是否忽略无更新且无失败的 Watchtower 扫描通知
    pub fn should_ignore_no_updates(&self) -> bool {
        self.ignore_no_updates.unwrap_or(false)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InletType {
    Github,
    Http,
    Watchtower,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OutletConfig {
    pub name: String,
    #[serde(rename = "type")]
    pub outlet_type: OutletType,
    #[serde(default)]
    pub webhook_url: Option<String>,
    #[serde(default)]
    pub bot_token: Option<String>,
    #[serde(default)]
    pub chat_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OutletType {
    Wecom,
    Telegram,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RetryConfig {
    pub max_attempts: u32,
    pub initial_delay_ms: u64,
}

pub fn default_retry_config() -> RetryConfig {
    RetryConfig {
        max_attempts: 3,
        initial_delay_ms: 1000,
    }
}

impl Config {
    /// 从文件加载配置
    pub fn from_file(path: &str) -> Result<Self> {
        let content = fs::read_to_string(path)
            .with_context(|| format!("Failed to read config file: {}", path))?;

        let config: Config = serde_json::from_str(&content)
            .with_context(|| format!("Failed to parse config file: {}", path))?;

        config.validate()?;
        Ok(config)
    }

    /// 验证配置的有效性
    fn validate(&self) -> Result<()> {
        // 检查入口名称与路径唯一性
        let mut inlet_names = std::collections::HashSet::new();
        let mut inlet_paths = std::collections::HashSet::new();
        for inlet in &self.inlets {
            if !inlet_names.insert(inlet.name.clone()) {
                anyhow::bail!("Duplicate inlet name: {}", inlet.name);
            }
            if !inlet.path.starts_with('/') {
                anyhow::bail!(
                    "Inlet '{}' path must start with '/': {}",
                    inlet.name,
                    inlet.path
                );
            }
            if !inlet_paths.insert(inlet.path.clone()) {
                anyhow::bail!("Duplicate inlet path: {}", inlet.path);
            }
        }

        // 检查出口名称唯一性
        let mut outlet_names = std::collections::HashSet::new();
        for outlet in &self.outlets {
            if !outlet_names.insert(outlet.name.clone()) {
                anyhow::bail!("Duplicate outlet name: {}", outlet.name);
            }

            match outlet.outlet_type {
                OutletType::Wecom => {
                    if outlet.webhook_url.as_deref().is_none() {
                        anyhow::bail!("WeCom outlet '{}' requires 'webhook_url'", outlet.name);
                    }
                }
                OutletType::Telegram => {
                    if outlet.bot_token.as_deref().is_none() {
                        anyhow::bail!("Telegram outlet '{}' requires 'bot_token'", outlet.name);
                    }
                    if outlet.chat_id.as_deref().is_none() {
                        anyhow::bail!("Telegram outlet '{}' requires 'chat_id'", outlet.name);
                    }
                }
            }
        }

        // 验证路由配置
        for (inlet_name, outlet_list) in &self.routes {
            // 检查入口是否存在
            if !inlet_names.contains(inlet_name) {
                anyhow::bail!("Route references non-existent inlet: {}", inlet_name);
            }

            // 检查出口是否存在
            for outlet_name in outlet_list {
                if !outlet_names.contains(outlet_name) {
                    anyhow::bail!(
                        "Route '{}' references non-existent outlet: {}",
                        inlet_name,
                        outlet_name
                    );
                }
            }
        }

        Ok(())
    }

    /// 根据入口名称查找路由的出口
    pub fn find_outlets_for_inlet(&self, inlet_name: &str) -> Vec<&OutletConfig> {
        self.routes
            .get(inlet_name)
            .map(|outlet_names| {
                outlet_names
                    .iter()
                    .filter_map(|name| self.outlets.iter().find(|o| &o.name == name))
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_validation() {
        let config = Config {
            server: ServerConfig {
                host: "0.0.0.0".to_string(),
                port: 8080,
            },
            inlets: vec![InletConfig {
                name: "test".to_string(),
                inlet_type: InletType::Github,
                path: "/webhook".to_string(),
                repositories: None,
                workflow_run_actions: None,
                containers: None,
                ignore_no_updates: None,
            }],
            outlets: vec![OutletConfig {
                name: "wecom".to_string(),
                outlet_type: OutletType::Wecom,
                webhook_url: Some("https://example.com".to_string()),
                bot_token: None,
                chat_id: None,
            }],
            routes: {
                let mut map = HashMap::new();
                map.insert("test".to_string(), vec!["wecom".to_string()]);
                map
            },
            retry: default_retry_config(),
        };

        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_inlet_repositories_deserialize() {
        let json_str = r#"{
            "name": "gh",
            "type": "github",
            "path": "/webhook/github",
            "repositories": ["owner/repo1", "owner/*", "repo2"]
        }"#;

        let inlet: InletConfig = serde_json::from_str(json_str).unwrap();
        assert_eq!(
            inlet.repositories,
            Some(vec![
                "owner/repo1".to_string(),
                "owner/*".to_string(),
                "repo2".to_string()
            ])
        );

        // 单个字符串反序列化
        let json_single = r#"{
            "name": "gh",
            "type": "github",
            "path": "/webhook/github",
            "repositories": "owner/repo1"
        }"#;
        let inlet_single: InletConfig = serde_json::from_str(json_single).unwrap();
        assert_eq!(inlet_single.repositories, Some(vec!["owner/repo1".to_string()]));

        // alias allowed_repositories
        let json_alias = r#"{
            "name": "gh",
            "type": "github",
            "path": "/webhook/github",
            "allowed_repositories": ["owner/repo1"]
        }"#;
        let inlet_alias: InletConfig = serde_json::from_str(json_alias).unwrap();
        assert_eq!(inlet_alias.repositories, Some(vec!["owner/repo1".to_string()]));
    }

    #[test]
    fn test_inlet_repo_matching() {
        let inlet = InletConfig {
            name: "gh".to_string(),
            inlet_type: InletType::Github,
            path: "/webhook/github".to_string(),
            repositories: Some(vec![
                "octocat/hello-world".to_string(),
                "my-org/*".to_string(),
                "special-repo".to_string(),
            ]),
            workflow_run_actions: None,
            containers: None,
            ignore_no_updates: None,
        };

        // 精确匹配 owner/repo（忽略大小写）
        assert!(inlet.is_repo_allowed("octocat/hello-world", "hello-world"));
        assert!(inlet.is_repo_allowed("OctoCat/Hello-World", "Hello-World"));

        // 通配符匹配 owner/*
        assert!(inlet.is_repo_allowed("my-org/project-a", "project-a"));
        assert!(inlet.is_repo_allowed("MY-ORG/project-b", "project-b"));
        assert!(!inlet.is_repo_allowed("other-org/project-a", "project-a"));

        // 单独仓库名称匹配 repo
        assert!(inlet.is_repo_allowed("any-owner/special-repo", "special-repo"));
        assert!(inlet.is_repo_allowed("special-repo", "special-repo"));

        // 未在列表中的仓库
        assert!(!inlet.is_repo_allowed("octocat/other-repo", "other-repo"));

        // 如果未配置 repositories，则默认允许全部
        let inlet_none = InletConfig {
            name: "gh".to_string(),
            inlet_type: InletType::Github,
            path: "/webhook/github".to_string(),
            repositories: None,
            workflow_run_actions: None,
            containers: None,
            ignore_no_updates: None,
        };
        assert!(inlet_none.is_repo_allowed("any/repo", "repo"));
    }

    #[test]
    fn test_inlet_workflow_run_actions_deserialization() {
        // array
        let json_array = r#"{
            "name": "gh",
            "type": "github",
            "path": "/webhook/github",
            "workflow_run_actions": ["completed", "in_progress"]
        }"#;
        let inlet_array: InletConfig = serde_json::from_str(json_array).unwrap();
        assert_eq!(
            inlet_array.workflow_run_actions,
            Some(vec!["completed".to_string(), "in_progress".to_string()])
        );

        // single string
        let json_single = r#"{
            "name": "gh",
            "type": "github",
            "path": "/webhook/github",
            "workflow_actions": "completed"
        }"#;
        let inlet_single: InletConfig = serde_json::from_str(json_single).unwrap();
        assert_eq!(
            inlet_single.workflow_run_actions,
            Some(vec!["completed".to_string()])
        );
    }

    #[test]
    fn test_inlet_workflow_run_action_matching() {
        let inlet = InletConfig {
            name: "gh".to_string(),
            inlet_type: InletType::Github,
            path: "/webhook/github".to_string(),
            repositories: None,
            workflow_run_actions: Some(vec!["completed".to_string(), "in_progress".to_string()]),
            containers: None,
            ignore_no_updates: None,
        };

        assert!(inlet.is_workflow_run_action_allowed("completed"));
        assert!(inlet.is_workflow_run_action_allowed("Completed"));
        assert!(inlet.is_workflow_run_action_allowed("in_progress"));
        assert!(!inlet.is_workflow_run_action_allowed("requested"));
        assert!(!inlet.is_workflow_run_action_allowed("unknown"));

        // 未配置时默认允许全部
        let inlet_none = InletConfig {
            name: "gh".to_string(),
            inlet_type: InletType::Github,
            path: "/webhook/github".to_string(),
            repositories: None,
            workflow_run_actions: None,
            containers: None,
            ignore_no_updates: None,
        };
        assert!(inlet_none.is_workflow_run_action_allowed("requested"));
        assert!(inlet_none.is_workflow_run_action_allowed("completed"));
    }

    #[test]
    fn test_duplicate_inlet_path_validation() {
        let config = Config {
            server: ServerConfig {
                host: "0.0.0.0".to_string(),
                port: 8080,
            },
            inlets: vec![
                InletConfig {
                    name: "gh".to_string(),
                    inlet_type: InletType::Github,
                    path: "/webhook/same".to_string(),
                    repositories: None,
                    workflow_run_actions: None,
                    containers: None,
                    ignore_no_updates: None,
                },
                InletConfig {
                    name: "wt".to_string(),
                    inlet_type: InletType::Watchtower,
                    path: "/webhook/same".to_string(),
                    repositories: None,
                    workflow_run_actions: None,
                    containers: None,
                    ignore_no_updates: None,
                },
            ],
            outlets: vec![],
            routes: HashMap::new(),
            retry: default_retry_config(),
        };

        let err = config.validate().unwrap_err();
        assert!(err.to_string().contains("Duplicate inlet path"));
    }

    #[test]
    fn test_inlet_path_must_start_with_slash() {
        let config = Config {
            server: ServerConfig {
                host: "0.0.0.0".to_string(),
                port: 8080,
            },
            inlets: vec![InletConfig {
                name: "wt".to_string(),
                inlet_type: InletType::Watchtower,
                path: "webhook/watchtower".to_string(),
                repositories: None,
                workflow_run_actions: None,
                containers: None,
                ignore_no_updates: None,
            }],
            outlets: vec![],
            routes: HashMap::new(),
            retry: default_retry_config(),
        };

        let err = config.validate().unwrap_err();
        assert!(err.to_string().contains("must start with '/'"));
    }

    #[test]
    fn test_watchtower_inlet_config_options() {
        let json_str = r#"{
            "name": "wt",
            "type": "watchtower",
            "path": "/webhook/watchtower",
            "containers": ["web-*", "/nginx", "*-worker"],
            "ignore_no_updates": true
        }"#;

        let inlet: InletConfig = serde_json::from_str(json_str).unwrap();
        assert!(inlet.should_ignore_no_updates());

        assert!(inlet.is_container_allowed("web-frontend"));
        assert!(inlet.is_container_allowed("/WEB-API"));
        assert!(inlet.is_container_allowed("nginx"));
        assert!(inlet.is_container_allowed("/nginx"));
        assert!(inlet.is_container_allowed("queue-worker"));
        assert!(!inlet.is_container_allowed("postgres"));
    }

    #[test]
    fn test_example_config_is_valid() {
        let config = Config::from_file("config.example.json");
        assert!(config.is_ok(), "config.example.json should be valid: {:?}", config.err());
    }
}
