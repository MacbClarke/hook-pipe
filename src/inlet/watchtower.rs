use super::Message;
use crate::config::InletConfig;
use serde_json::Value;

/// Watchtower 扫描与更新统计摘要
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchtowerSummary {
    pub scanned: usize,
    pub updated: usize,
    pub failed: usize,
    pub skipped: usize,
    pub stale: usize,
    pub fresh: usize,
}

/// 单个容器的更新状态
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerState {
    Updated,
    Failed,
    Stale,
    Skipped,
    Fresh,
    Other(String),
}

/// 单个容器的通知条目
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerEntry {
    pub name: String,
    pub image: Option<String>,
    pub from_id: Option<String>,
    pub to_id: Option<String>,
    pub state: ContainerState,
    pub error: Option<String>,
}

/// 解析后的 Watchtower 通知事件
#[derive(Debug, Clone)]
pub struct WatchtowerEvent {
    pub title: String,
    pub raw_message: String,
    pub hostname: Option<String>,
    pub summary: Option<WatchtowerSummary>,
    pub containers: Vec<ContainerEntry>,
    pub extra_fields: Vec<(String, String)>,
}

impl WatchtowerEvent {
    /// 是否为“仅扫描、无更新且无失败”的常规报告
    pub fn is_no_updates(&self) -> bool {
        let Some(summary) = &self.summary else {
            return false;
        };

        let has_notable_container = self
            .containers
            .iter()
            .any(|c| matches!(c.state, ContainerState::Updated | ContainerState::Failed));

        summary.updated == 0 && summary.failed == 0 && !has_notable_container
    }

    /// 检查事件中的容器是否命中 inlet 的容器白名单
    /// - 未配置白名单时始终返回 true
    /// - 事件未提取到具体容器名（如启动通知、自定义文本）时默认放行
    pub fn matches_containers(&self, inlet_config: &InletConfig) -> bool {
        match &inlet_config.containers {
            Some(list) if !list.is_empty() => {
                if self.containers.is_empty() {
                    true
                } else {
                    self.containers
                        .iter()
                        .any(|entry| inlet_config.is_container_allowed(&entry.name))
                }
            }
            _ => true,
        }
    }

    /// 转换为统一的内部消息格式
    pub fn to_message(&self) -> Message {
        let has_structured_info = self.summary.is_some() || !self.containers.is_empty();

        let has_failures = self.summary.as_ref().is_some_and(|s| s.failed > 0)
            || self
                .containers
                .iter()
                .any(|c| matches!(c.state, ContainerState::Failed));

        let has_updates = self.summary.as_ref().is_some_and(|s| s.updated > 0)
            || self
                .containers
                .iter()
                .any(|c| matches!(c.state, ContainerState::Updated));

        let message_type = if has_failures {
            "update_failed"
        } else if has_updates {
            "update_succeeded"
        } else if self.summary.is_some() {
            "report"
        } else {
            "notification"
        };

        let mut content = if has_structured_info {
            self.format_structured_content(has_failures, has_updates)
        } else if self.raw_message.trim().is_empty() {
            "No message provided".to_string()
        } else {
            self.raw_message.trim().to_string()
        };

        if !self.extra_fields.is_empty() {
            content.push_str("\n\n**Additional Information:**\n");
            for (key, value) in &self.extra_fields {
                content.push_str(&format!("- **{}**: {}\n", key, value));
            }
        }

        Message::new(
            self.title.clone(),
            content,
            "watchtower".to_string(),
            message_type.to_string(),
        )
    }

    fn format_structured_content(&self, has_failures: bool, has_updates: bool) -> String {
        let mut lines = Vec::new();

        let status_header = if has_failures {
            "❌ **Watchtower Update Failed**"
        } else if has_updates {
            "✅ **Watchtower Update Completed**"
        } else {
            "ℹ️ **Watchtower Check Completed**"
        };
        lines.push(status_header.to_string());
        lines.push(String::new());

        if let Some(host) = &self.hostname {
            lines.push(format!("**Host:** `{}`", host));
        }

        if let Some(summary) = &self.summary {
            let mut parts = vec![
                format!("Scanned `{}`", summary.scanned),
                format!("Updated `{}`", summary.updated),
                format!("Failed `{}`", summary.failed),
            ];
            if summary.stale > 0 {
                parts.push(format!("Stale `{}`", summary.stale));
            }
            if summary.skipped > 0 {
                parts.push(format!("Skipped `{}`", summary.skipped));
            }
            if summary.fresh > 0 {
                parts.push(format!("Fresh `{}`", summary.fresh));
            }
            lines.push(format!("**Summary:** {}", parts.join(" | ")));
        }

        let updated: Vec<_> = self
            .containers
            .iter()
            .filter(|c| matches!(c.state, ContainerState::Updated))
            .collect();
        let failed: Vec<_> = self
            .containers
            .iter()
            .filter(|c| matches!(c.state, ContainerState::Failed))
            .collect();
        let stale: Vec<_> = self
            .containers
            .iter()
            .filter(|c| matches!(c.state, ContainerState::Stale))
            .collect();
        let skipped: Vec<_> = self
            .containers
            .iter()
            .filter(|c| matches!(c.state, ContainerState::Skipped))
            .collect();
        let others: Vec<_> = self
            .containers
            .iter()
            .filter(|c| matches!(c.state, ContainerState::Other(_)))
            .collect();

        if !updated.is_empty() {
            lines.push(String::new());
            lines.push("**Updated Containers:**".to_string());
            for entry in updated {
                lines.push(format_container_line("🔄", entry));
            }
        }

        if !failed.is_empty() {
            lines.push(String::new());
            lines.push("**Failed Containers:**".to_string());
            for entry in failed {
                lines.push(format_container_line("❌", entry));
            }
        }

        if !stale.is_empty() {
            lines.push(String::new());
            lines.push("**Stale Containers:**".to_string());
            for entry in stale {
                lines.push(format_container_line("⚠️", entry));
            }
        }

        if !skipped.is_empty() {
            lines.push(String::new());
            lines.push("**Skipped Containers:**".to_string());
            for entry in skipped {
                lines.push(format_container_line("⏭️", entry));
            }
        }

        if !others.is_empty() {
            lines.push(String::new());
            lines.push("**Containers:**".to_string());
            for entry in others {
                lines.push(format_container_line("📦", entry));
            }
        }

        lines.join("\n")
    }
}

/// Watchtower webhook inlet
pub struct WatchtowerInlet;

impl WatchtowerInlet {
    /// 解析原始 HTTP body（自动兼容 JSON 报告、Shoutrrr JSON、Shoutrrr 纯文本）
    pub fn parse_body(body: &[u8], header_title: Option<&str>) -> WatchtowerEvent {
        let trimmed = trim_ascii_whitespace(body);

        if let Ok(value) = serde_json::from_slice::<Value>(trimmed) {
            match value {
                Value::Object(_) => return Self::parse_json(value, header_title),
                Value::String(text) => return Self::parse_text(&text, header_title),
                other => {
                    let text = serde_json::to_string_pretty(&other).unwrap_or_default();
                    return Self::parse_text(&text, header_title);
                }
            }
        }

        let text = String::from_utf8_lossy(trimmed);
        Self::parse_text(&text, header_title)
    }

    /// 将 Watchtower JSON webhook payload 转换为统一的消息格式
    #[cfg(test)]
    pub fn to_message(payload: Value) -> Message {
        Self::parse_json(payload, None).to_message()
    }

    /// 解析 JSON payload（支持结构化 Report JSON 与 Shoutrrr Generic JSON）
    pub fn parse_json(payload: Value, header_title: Option<&str>) -> WatchtowerEvent {
        // 1. 优先识别顶层结构化 Watchtower 报告（或包含 report 子对象）
        if let Some(report_obj) = Self::find_structured_report(&payload) {
            return Self::parse_structured_report(&payload, report_obj, header_title);
        }

        let title = Self::extract_string_field(&payload, &["title", "Title", "subject", "Subject"])
            .or_else(|| {
                header_title
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            });

        let message_text = Self::extract_string_field(
            &payload,
            &[
                "message", "Message", "text", "Text", "body", "Body", "content", "Content",
            ],
        )
        .unwrap_or_default();

        // 2. 如果 message 字段内部本身是 JSON 格式的 Watchtower 报告（例如 WATCHTOWER_NOTIFICATION_TEMPLATE 输出 JSON）
        let trimmed_msg = message_text.trim();
        if trimmed_msg.starts_with('{')
            && let Ok(inner_json) = serde_json::from_str::<Value>(trimmed_msg)
            && let Some(report_obj) = Self::find_structured_report(&inner_json)
        {
            let mut event = Self::parse_structured_report(
                &inner_json,
                report_obj,
                title.as_deref().or(header_title),
            );
            if event.hostname.is_none() {
                event.hostname =
                    Self::extract_string_field(&payload, &["hostname", "Hostname", "host", "Host"]);
            }
            let outer_extra = Self::collect_extra_fields(&payload, true);
            for item in outer_extra {
                if !event.extra_fields.iter().any(|(k, _)| k == &item.0) {
                    event.extra_fields.push(item);
                }
            }
            return event;
        }

        // 3. 解析 Shoutrrr generic JSON 中的文本消息
        let (summary, containers) = parse_watchtower_text(&message_text);
        let has_structured = summary.is_some() || !containers.is_empty();

        let hostname = if has_structured {
            Self::extract_string_field(&payload, &["hostname", "Hostname", "host", "Host"])
        } else {
            None
        };

        let extra_fields = Self::collect_extra_fields(&payload, has_structured);
        let resolved_title = title.unwrap_or_else(|| derive_default_title(&summary, &containers));

        WatchtowerEvent {
            title: resolved_title,
            raw_message: message_text,
            hostname,
            summary,
            containers,
            extra_fields,
        }
    }

    /// 解析纯文本 Watchtower 通知（如未开启 `?template=json` 的 Shoutrrr generic webhook）
    pub fn parse_text(text: &str, header_title: Option<&str>) -> WatchtowerEvent {
        let trimmed = text.trim();
        let (summary, containers) = parse_watchtower_text(trimmed);

        let title = header_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| derive_default_title(&summary, &containers));

        WatchtowerEvent {
            title,
            raw_message: trimmed.to_string(),
            hostname: None,
            summary,
            containers,
            extra_fields: Vec::new(),
        }
    }

    fn find_structured_report(payload: &Value) -> Option<&serde_json::Map<String, Value>> {
        let obj = payload.as_object()?;
        if is_report_object(obj) {
            return Some(obj);
        }
        for key in ["report", "Report"] {
            if let Some(nested) = obj.get(key).and_then(|v| v.as_object())
                && is_report_object(nested)
            {
                return Some(nested);
            }
        }
        None
    }

    fn parse_structured_report(
        root: &Value,
        report: &serde_json::Map<String, Value>,
        fallback_title: Option<&str>,
    ) -> WatchtowerEvent {
        let updated = extract_report_entries(report, &["updated", "Updated"], ContainerState::Updated);
        let failed = extract_report_entries(report, &["failed", "Failed"], ContainerState::Failed);
        let stale = extract_report_entries(report, &["stale", "Stale"], ContainerState::Stale);
        let skipped = extract_report_entries(report, &["skipped", "Skipped"], ContainerState::Skipped);
        let fresh = extract_report_entries(report, &["fresh", "Fresh"], ContainerState::Fresh);
        let scanned_count = extract_report_count(report, &["scanned", "Scanned"]);

        let mut containers = Vec::new();
        containers.extend(updated.iter().cloned());
        containers.extend(failed.iter().cloned());
        containers.extend(stale.iter().cloned());
        containers.extend(skipped.iter().cloned());

        let inferred_scanned = updated.len() + failed.len() + stale.len() + skipped.len() + fresh.len();
        let summary = WatchtowerSummary {
            scanned: scanned_count.unwrap_or(inferred_scanned).max(inferred_scanned),
            updated: updated.len(),
            failed: failed.len(),
            skipped: skipped.len(),
            stale: stale.len(),
            fresh: fresh.len(),
        };

        let hostname = Self::extract_string_field(root, &["hostname", "Hostname", "host", "Host"])
            .or_else(|| {
                report
                    .get("hostname")
                    .or_else(|| report.get("Hostname"))
                    .or_else(|| report.get("host"))
                    .or_else(|| report.get("Host"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            });

        let title = Self::extract_string_field(root, &["title", "Title", "subject", "Subject"])
            .or_else(|| {
                fallback_title
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| derive_default_title(&Some(summary.clone()), &containers));

        let extra_fields = Self::collect_extra_fields(root, true);

        WatchtowerEvent {
            title,
            raw_message: String::new(),
            hostname,
            summary: Some(summary),
            containers,
            extra_fields,
        }
    }

    fn collect_extra_fields(payload: &Value, exclude_host_and_report: bool) -> Vec<(String, String)> {
        let Some(obj) = payload.as_object() else {
            return Vec::new();
        };

        let base_known = [
            "title", "Title", "message", "Message", "text", "Text", "body", "Body", "content",
            "Content", "subject", "Subject",
        ];

        let structured_known = [
            "hostname", "Hostname", "host", "Host", "report", "Report", "scanned", "Scanned",
            "updated", "Updated", "failed", "Failed", "skipped", "Skipped", "stale", "Stale",
            "fresh", "Fresh",
        ];

        obj.iter()
            .filter(|(k, _)| {
                let key = k.as_str();
                if base_known.contains(&key) {
                    return false;
                }
                if exclude_host_and_report && structured_known.contains(&key) {
                    return false;
                }
                true
            })
            .map(|(k, value)| {
                let value_str = match value {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    _ => serde_json::to_string_pretty(value).unwrap_or_default(),
                };
                (k.clone(), value_str)
            })
            .collect()
    }

    /// 从 JSON payload 中提取字符串字段，尝试多个可能的字段名
    fn extract_string_field(payload: &Value, field_names: &[&str]) -> Option<String> {
        for field_name in field_names {
            if let Some(value) = payload.get(field_name)
                && let Some(s) = value.as_str()
                && !s.trim().is_empty()
            {
                return Some(s.to_string());
            }
        }
        None
    }
}

fn trim_ascii_whitespace(mut bytes: &[u8]) -> &[u8] {
    while let Some((first, rest)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    while let Some((last, rest)) = bytes.split_last() {
        if last.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn is_report_object(obj: &serde_json::Map<String, Value>) -> bool {
    const REPORT_KEYS: &[&str] = &[
        "updated", "Updated", "failed", "Failed", "scanned", "Scanned", "skipped", "Skipped",
        "stale", "Stale", "fresh", "Fresh",
    ];
    REPORT_KEYS
        .iter()
        .any(|key| obj.get(*key).is_some_and(|v| v.is_array()))
}

fn extract_report_count(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<usize> {
    for key in keys {
        if let Some(val) = obj.get(*key) {
            if let Some(arr) = val.as_array() {
                return Some(arr.len());
            }
            if let Some(num) = val.as_u64() {
                return Some(num as usize);
            }
        }
    }
    None
}

fn extract_report_entries(
    obj: &serde_json::Map<String, Value>,
    keys: &[&str],
    state: ContainerState,
) -> Vec<ContainerEntry> {
    for key in keys {
        if let Some(arr) = obj.get(*key).and_then(|v| v.as_array()) {
            return arr
                .iter()
                .filter_map(|item| parse_report_container_value(item, state.clone()))
                .collect();
        }
    }
    Vec::new()
}

fn parse_report_container_value(item: &Value, state: ContainerState) -> Option<ContainerEntry> {
    match item {
        Value::String(name) => {
            let name = normalize_container_name(name);
            if name.is_empty() {
                return None;
            }
            Some(ContainerEntry {
                name,
                image: None,
                from_id: None,
                to_id: None,
                state,
                error: None,
            })
        }
        Value::Object(map) => {
            let raw_name = get_str_any(map, &["name", "Name", "container", "Container"])?;
            let name = normalize_container_name(&raw_name);
            if name.is_empty() {
                return None;
            }
            let image = get_str_any(map, &["image", "Image", "image_name", "ImageName"]);
            let from_id = get_str_any(
                map,
                &[
                    "from",
                    "From",
                    "current_image_id",
                    "CurrentImageID",
                    "old_image_id",
                ],
            )
            .map(|id| shorten_image_id(&id));
            let to_id = get_str_any(
                map,
                &[
                    "to",
                    "To",
                    "latest_image_id",
                    "LatestImageID",
                    "new_image_id",
                ],
            )
            .map(|id| shorten_image_id(&id));
            let error = get_str_any(map, &["error", "Error", "reason", "Reason"]);

            Some(ContainerEntry {
                name,
                image,
                from_id,
                to_id,
                state,
                error,
            })
        }
        _ => None,
    }
}

fn get_str_any(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(s) = map.get(*key).and_then(|v| v.as_str()) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn derive_default_title(
    summary: &Option<WatchtowerSummary>,
    containers: &[ContainerEntry],
) -> String {
    let failed = summary
        .as_ref()
        .map(|s| s.failed)
        .unwrap_or_else(|| {
            containers
                .iter()
                .filter(|c| matches!(c.state, ContainerState::Failed))
                .count()
        });
    let updated = summary
        .as_ref()
        .map(|s| s.updated)
        .unwrap_or_else(|| {
            containers
                .iter()
                .filter(|c| matches!(c.state, ContainerState::Updated))
                .count()
        });

    if failed > 0 {
        format!("Watchtower Update Failed ({} failed)", failed)
    } else if updated > 0 {
        format!("Watchtower Updated {} Container(s)", updated)
    } else if summary.is_some() {
        "Watchtower Scan Report".to_string()
    } else {
        "Watchtower Notification".to_string()
    }
}

fn format_container_line(emoji: &str, entry: &ContainerEntry) -> String {
    let mut line = format!("- {} `{}`", emoji, entry.name);
    if let Some(image) = &entry.image {
        line.push_str(&format!(" (`{}`)", image));
    }

    match (&entry.from_id, &entry.to_id) {
        (Some(from), Some(to)) => {
            line.push_str(&format!(": `{}` → `{}`", from, to));
        }
        (None, Some(to)) => {
            line.push_str(&format!(": → `{}`", to));
        }
        (Some(from), None) => {
            line.push_str(&format!(": `{}`", from));
        }
        (None, None) => {}
    }

    if let Some(error) = &entry.error {
        line.push_str(&format!(": {}", error));
    } else if let ContainerState::Other(detail) = &entry.state {
        line.push_str(&format!(": {}", detail));
    }

    line
}

fn normalize_container_name(raw: &str) -> String {
    raw.trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim_start_matches('/')
        .to_string()
}

fn shorten_image_id(raw: &str) -> String {
    let cleaned = raw
        .trim()
        .trim_matches(|c| c == '(' || c == ')' || c == ',' || c == '.')
        .strip_prefix("sha256:")
        .unwrap_or_else(|| {
            raw.trim()
                .trim_matches(|c| c == '(' || c == ')' || c == ',' || c == '.')
        });

    if cleaned.len() > 12 && cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
        cleaned[..12].to_string()
    } else {
        cleaned.to_string()
    }
}

/// 解析 Watchtower 文本内容（同时兼容 Report 模板格式与传统日志格式）
fn parse_watchtower_text(text: &str) -> (Option<WatchtowerSummary>, Vec<ContainerEntry>) {
    let mut summary: Option<WatchtowerSummary> = None;
    let mut containers: Vec<ContainerEntry> = Vec::new();
    let mut last_found_image: Option<(String, Option<String>)> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        // 1. 尝试解析摘要行（如 "4 Scanned, 1 Updated, 0 Failed" 或 "Session done: Scanned=4, Updated=1, Failed=0"）
        if let Some(parsed_summary) = parse_summary_line(line) {
            summary = Some(parsed_summary);
            continue;
        }

        // 2. 尝试解析 Report 模板的容器行（如 "- my-app (nginx:latest): Updated from abc to def"）
        if let Some(entry) = parse_report_bullet_line(line) {
            upsert_container(&mut containers, entry);
            continue;
        }

        // 3. 尝试解析传统日志行
        if let Some((image, new_id)) = parse_found_new_image_line(line) {
            last_found_image = Some((image, new_id));
            continue;
        }

        if let Some(entry) = parse_legacy_log_line(line, &last_found_image) {
            upsert_container(&mut containers, entry);
        }
    }

    (summary, containers)
}

fn upsert_container(containers: &mut Vec<ContainerEntry>, incoming: ContainerEntry) {
    if let Some(existing) = containers
        .iter_mut()
        .find(|c| c.name.eq_ignore_ascii_case(&incoming.name))
    {
        if existing.image.is_none() {
            existing.image = incoming.image;
        }
        if existing.from_id.is_none() {
            existing.from_id = incoming.from_id;
        }
        if existing.to_id.is_none() {
            existing.to_id = incoming.to_id;
        }
        if incoming.error.is_some() {
            existing.error = incoming.error;
            existing.state = ContainerState::Failed;
        } else if !matches!(existing.state, ContainerState::Failed) {
            existing.state = incoming.state;
        }
    } else {
        containers.push(incoming);
    }
}

/// 解析摘要行：
/// - `4 Scanned, 1 Updated, 0 Failed`
/// - `Session done: Scanned=4, Updated=1, Failed=0`
/// - `Scanned=4, Updated=1, Failed=0`
fn parse_summary_line(line: &str) -> Option<WatchtowerSummary> {
    let body = line
        .strip_prefix("Session done:")
        .or_else(|| line.strip_prefix("session done:"))
        .unwrap_or(line)
        .trim();

    let mut summary = WatchtowerSummary::default();
    let mut matched_fields = 0usize;

    for part in body.split(',') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }

        let parsed = if let Some((k, v)) = token.split_once('=').or_else(|| token.split_once(':')) {
            v.trim().parse::<usize>().ok().map(|n| (k.trim(), n))
        } else {
            let mut pieces = token.split_whitespace();
            let first = pieces.next();
            let second = pieces.next();
            if pieces.next().is_some() {
                None
            } else if let (Some(num_str), Some(label)) = (first, second) {
                num_str.parse::<usize>().ok().map(|n| (label, n))
            } else {
                None
            }
        };

        let (label, value) = parsed?;

        match label.to_ascii_lowercase().as_str() {
            "scanned" => {
                summary.scanned = value;
                matched_fields += 1;
            }
            "updated" => {
                summary.updated = value;
                matched_fields += 1;
            }
            "failed" => {
                summary.failed = value;
                matched_fields += 1;
            }
            "skipped" => {
                summary.skipped = value;
                matched_fields += 1;
            }
            "stale" => {
                summary.stale = value;
                matched_fields += 1;
            }
            "fresh" => {
                summary.fresh = value;
                matched_fields += 1;
            }
            _ => return None,
        }
    }

    if matched_fields >= 2 {
        Some(summary)
    } else {
        None
    }
}

/// 解析 Watchtower Report 模板中的容器条目：
/// - `- my-app (ghcr.io/foo/bar:latest): Updated from a1b2c3d4 to e5f6g7h8`
/// - `- my-app (nginx:latest): a1b2c3d4 updated to e5f6g7h8`
/// - `- broken-app (my/img:latest): Failed: pull access denied`
/// - `- my-app (nginx:latest): Stale`
fn parse_report_bullet_line(line: &str) -> Option<ContainerEntry> {
    let rest = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))?
        .trim();

    // 查找 "): " 或 ": " 分隔符
    let (head, detail) = if let Some(idx) = rest.find("): ") {
        (&rest[..idx + 1], rest[idx + 3..].trim())
    } else {
        let (h, d) = rest.split_once(": ")?;
        (h.trim(), d.trim())
    };

    if head.is_empty() || detail.is_empty() {
        return None;
    }

    let (raw_name, image) = if let (Some(open), Some(close)) = (head.find('('), head.rfind(')'))
        && close > open
    {
        let n = head[..open].trim();
        let img = head[open + 1..close].trim();
        (
            n,
            if img.is_empty() {
                None
            } else {
                Some(img.to_string())
            },
        )
    } else {
        (head, None)
    };

    let name = normalize_container_name(raw_name);
    if name.is_empty() {
        return None;
    }

    let lower = detail.to_ascii_lowercase();
    if lower.starts_with("failed") || lower.starts_with("error") {
        let err = detail
            .split_once(':')
            .map(|(_, msg)| msg.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| Some(detail.to_string()));
        return Some(ContainerEntry {
            name,
            image,
            from_id: None,
            to_id: None,
            state: ContainerState::Failed,
            error: err,
        });
    }

    if lower.contains("updated") {
        let (from_id, to_id) = extract_update_ids(detail);
        return Some(ContainerEntry {
            name,
            image,
            from_id,
            to_id,
            state: ContainerState::Updated,
            error: None,
        });
    }

    if lower.starts_with("stale") {
        return Some(ContainerEntry {
            name,
            image,
            from_id: None,
            to_id: None,
            state: ContainerState::Stale,
            error: None,
        });
    }

    if lower.starts_with("skipped") {
        return Some(ContainerEntry {
            name,
            image,
            from_id: None,
            to_id: None,
            state: ContainerState::Skipped,
            error: None,
        });
    }

    if lower.starts_with("fresh") {
        return Some(ContainerEntry {
            name,
            image,
            from_id: None,
            to_id: None,
            state: ContainerState::Fresh,
            error: None,
        });
    }

    Some(ContainerEntry {
        name,
        image,
        from_id: None,
        to_id: None,
        state: ContainerState::Other(detail.to_string()),
        error: None,
    })
}

fn extract_update_ids(detail: &str) -> (Option<String>, Option<String>) {
    let words: Vec<&str> = detail.split_whitespace().collect();
    // "Updated from <old> to <new>"
    for window in words.windows(4) {
        if window[0].eq_ignore_ascii_case("from") && window[2].eq_ignore_ascii_case("to") {
            return (
                Some(shorten_image_id(window[1])),
                Some(shorten_image_id(window[3])),
            );
        }
    }
    // "<old> updated to <new>"
    for window in words.windows(4) {
        if window[1].eq_ignore_ascii_case("updated") && window[2].eq_ignore_ascii_case("to") {
            return (
                Some(shorten_image_id(window[0])),
                Some(shorten_image_id(window[3])),
            );
        }
    }
    (None, None)
}

/// 解析 "Found new <image> image (<id>)"
fn parse_found_new_image_line(line: &str) -> Option<(String, Option<String>)> {
    let rest = line.strip_prefix("Found new ")?;
    let (image_part, after_image) = rest.split_once(" image")?;
    let image = image_part.trim().to_string();
    if image.is_empty() {
        return None;
    }

    let new_id = after_image
        .trim()
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .map(shorten_image_id);

    Some((image, new_id))
}

/// 解析传统 Watchtower 日志中的容器事件行
fn parse_legacy_log_line(
    line: &str,
    last_found_image: &Option<(String, Option<String>)>,
) -> Option<ContainerEntry> {
    // "Stopping /my-app (a1b2c3d4e5f6) with SIGTERM"
    if let Some(rest) = line.strip_prefix("Stopping ") {
        let mut parts = rest.split_whitespace();
        let raw_name = parts.next()?;
        let name = normalize_container_name(raw_name);
        if name.is_empty() {
            return None;
        }
        let from_id = parts
            .next()
            .filter(|t| t.starts_with('(') && t.ends_with(')'))
            .map(shorten_image_id);

        return Some(ContainerEntry {
            name,
            image: last_found_image.as_ref().map(|(img, _)| img.clone()),
            from_id,
            to_id: last_found_image.as_ref().and_then(|(_, id)| id.clone()),
            state: ContainerState::Updated,
            error: None,
        });
    }

    // "Creating /my-app"
    if let Some(rest) = line.strip_prefix("Creating ") {
        let raw_name = rest.split_whitespace().next()?;
        let name = normalize_container_name(raw_name);
        if name.is_empty() {
            return None;
        }
        return Some(ContainerEntry {
            name,
            image: last_found_image.as_ref().map(|(img, _)| img.clone()),
            from_id: None,
            to_id: last_found_image.as_ref().and_then(|(_, id)| id.clone()),
            state: ContainerState::Updated,
            error: None,
        });
    }

    // 'Unable to update container "/broken-app": pull access denied'
    if let Some(rest) = line
        .strip_prefix("Unable to update container ")
        .or_else(|| line.strip_prefix("Failed to update container "))
    {
        let (raw_name, err) = match rest.split_once(':') {
            Some((n, e)) => (n, Some(e.trim().to_string())),
            None => (rest, Some("Update failed".to_string())),
        };
        let name = normalize_container_name(raw_name);
        if name.is_empty() {
            return None;
        }
        return Some(ContainerEntry {
            name,
            image: None,
            from_id: None,
            to_id: None,
            state: ContainerState::Failed,
            error: err,
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_watchtower_default_format() {
        let payload = serde_json::json!({
            "title": "Container updated",
            "message": "my-app has been updated to latest version"
        });

        let message = WatchtowerInlet::to_message(payload);

        assert_eq!(message.metadata.source, "watchtower");
        assert_eq!(message.metadata.message_type, "notification");
        assert_eq!(message.title, "Container updated");
        assert!(message.content.contains("my-app has been updated"));
    }

    #[test]
    fn test_watchtower_with_extra_fields() {
        let payload = serde_json::json!({
            "title": "Update notification",
            "message": "Containers have been updated",
            "hostname": "server-01",
            "count": 3
        });

        let message = WatchtowerInlet::to_message(payload);

        assert_eq!(message.title, "Update notification");
        assert!(message.content.contains("Containers have been updated"));
        assert!(message.content.contains("hostname"));
        assert!(message.content.contains("server-01"));
        assert!(message.content.contains("count"));
    }

    #[test]
    fn test_watchtower_minimal() {
        let payload = serde_json::json!({});

        let message = WatchtowerInlet::to_message(payload);

        assert_eq!(message.metadata.source, "watchtower");
        assert_eq!(message.title, "Watchtower Notification");
        assert_eq!(message.content, "No message provided");
    }

    #[test]
    fn test_watchtower_custom_field_names() {
        let payload = serde_json::json!({
            "subject": "System alert",
            "body": "This is the notification body"
        });

        let message = WatchtowerInlet::to_message(payload);

        assert_eq!(message.title, "System alert");
        assert!(message.content.contains("This is the notification body"));
    }

    #[test]
    fn test_watchtower_report_mode_json() {
        let payload = serde_json::json!({
            "title": "Watchtower updates on prod-01",
            "hostname": "prod-01",
            "message": "4 Scanned, 1 Updated, 1 Failed\n  - web-app (ghcr.io/org/web:latest): Updated from 1111222233334444 to aaaabbbbccccdddd\n  - worker (ghcr.io/org/worker:latest): Failed: pull access denied"
        });

        let event = WatchtowerInlet::parse_json(payload, None);
        assert_eq!(
            event.summary,
            Some(WatchtowerSummary {
                scanned: 4,
                updated: 1,
                failed: 1,
                skipped: 0,
                stale: 0,
                fresh: 0,
            })
        );
        assert_eq!(event.containers.len(), 2);
        assert!(!event.is_no_updates());

        let msg = event.to_message();
        assert_eq!(msg.metadata.message_type, "update_failed");
        assert!(msg.content.contains("❌ **Watchtower Update Failed**"));
        assert!(msg.content.contains("**Host:** `prod-01`"));
        assert!(msg.content.contains("Scanned `4` | Updated `1` | Failed `1`"));
        assert!(msg.content.contains("`web-app` (`ghcr.io/org/web:latest`): `111122223333` → `aaaabbbbcccc`"));
        assert!(msg.content.contains("`worker` (`ghcr.io/org/worker:latest`): pull access denied"));
    }

    #[test]
    fn test_watchtower_legacy_plain_text_log() {
        let body = b"Found new nginx:latest image (abcdef1234567890)\n\
Stopping /nginx-proxy (1234567890abcdef) with SIGTERM\n\
Creating /nginx-proxy\n\
Removing image 1234567890abcdef\n\
Session done: Scanned=3, Updated=1, Failed=0";

        let event = WatchtowerInlet::parse_body(body, Some("Prod Watchtower"));
        assert_eq!(event.title, "Prod Watchtower");
        assert_eq!(event.containers.len(), 1);
        assert_eq!(event.containers[0].name, "nginx-proxy");
        assert_eq!(event.containers[0].image.as_deref(), Some("nginx:latest"));
        assert_eq!(event.containers[0].from_id.as_deref(), Some("1234567890ab"));
        assert_eq!(event.containers[0].to_id.as_deref(), Some("abcdef123456"));

        let msg = event.to_message();
        assert_eq!(msg.metadata.message_type, "update_succeeded");
        assert!(msg.content.contains("✅ **Watchtower Update Completed**"));
        assert!(msg.content.contains("`nginx-proxy` (`nginx:latest`): `1234567890ab` → `abcdef123456`"));
    }

    #[test]
    fn test_watchtower_structured_json_report() {
        let payload = serde_json::json!({
            "hostname": "edge-node-1",
            "scanned": [
                { "name": "/api", "image": "myorg/api:latest" },
                { "name": "/redis", "image": "redis:7" }
            ],
            "updated": [
                {
                    "name": "/api",
                    "image": "myorg/api:latest",
                    "current_image_id": "sha256:0123456789abcdef012345",
                    "latest_image_id": "sha256:fedcba9876543210fedcba"
                }
            ],
            "failed": []
        });

        let event = WatchtowerInlet::parse_json(payload, None);
        assert_eq!(event.title, "Watchtower Updated 1 Container(s)");
        assert_eq!(event.hostname.as_deref(), Some("edge-node-1"));
        assert_eq!(event.summary.as_ref().unwrap().scanned, 2);
        assert_eq!(event.summary.as_ref().unwrap().updated, 1);

        let msg = event.to_message();
        assert_eq!(msg.metadata.message_type, "update_succeeded");
        assert!(msg.content.contains("`api` (`myorg/api:latest`): `0123456789ab` → `fedcba987654`"));
    }

    #[test]
    fn test_watchtower_embedded_json_report_in_message() {
        let inner = serde_json::json!({
            "Scanned": [{ "Name": "/app" }],
            "Updated": [{ "Name": "/app", "ImageName": "org/app:v2", "CurrentImageID": "111111111111", "LatestImageID": "222222222222" }],
            "Failed": []
        });
        let payload = serde_json::json!({
            "title": "Cluster Watchtower",
            "message": inner.to_string()
        });

        let event = WatchtowerInlet::parse_json(payload, None);
        assert_eq!(event.title, "Cluster Watchtower");
        assert_eq!(event.containers.len(), 1);
        assert_eq!(event.containers[0].name, "app");
        let msg = event.to_message();
        assert_eq!(msg.metadata.message_type, "update_succeeded");
        assert!(msg.content.contains("`app` (`org/app:v2`): `111111111111` → `222222222222`"));
    }

    #[test]
    fn test_watchtower_no_updates_detection() {
        let body = b"Session done: Scanned=5, Updated=0, Failed=0";
        let event = WatchtowerInlet::parse_body(body, None);
        assert!(event.is_no_updates());
        let msg = event.to_message();
        assert_eq!(msg.metadata.message_type, "report");
        assert!(msg.content.contains("ℹ️ **Watchtower Check Completed**"));
    }

    #[test]
    fn test_watchtower_startup_message_is_not_treated_as_no_updates() {
        let body = b"Watchtower 1.7.1\nUsing notifications: generic\nChecking all containers";
        let event = WatchtowerInlet::parse_body(body, None);
        assert!(!event.is_no_updates());
        let msg = event.to_message();
        assert_eq!(msg.metadata.message_type, "notification");
        assert!(msg.content.contains("Watchtower 1.7.1"));
    }
}
