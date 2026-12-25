//! 组网 token 管理：白名单 + 有效期/启用日期 + 中继开关，管理员在网页上维护，落盘保存
//!
//! 白名单语义与命令行 `--white-token` 一致：
//! - 未启用限制时（enabled = false）任何 token 均可组网；
//! - 启用后只有列表内的 token 能完成注册，其余回 TokenError。
//!
//! 每条记录另外带四样管理信息（都在网页的「token 管理」里与 token 一同维护）：
//! - `valid_days` 有效期(天)，0 表示永久有效；按「首次注册起算」，即从该 token 第一次注册成功
//!   的当天开始算；到期日 = 启用日 + valid_days，为**最后可用日**，该日当天仍可注册，
//!   到该日 24:00（次日 0 点）才失效 —— 即「不足 1 天按 1 天算」，启用当天与到期日当天都能用；
//! - `activate_date` 启用日期，由服务端在该 token 首次注册成功当天自动写入，管理员不用手填；
//!   一旦写入即固定不变：保存时只沿用、不覆盖，改成永久有效也不清除，改回非 0 天数时按它重算到期日；
//!   只有先删除该 token、再重新添加同名 token，才会重新生成新的启用日期；
//! - `relay` 是否允许中继(走服务端转发)，缺省 true；关闭后服务端只是不再代为转发该 token 的
//!   客户端间数据流量，注册、拉取设备列表等组网信息照常提供，在线设备不受影响、不会被断开；
//! - `max_online` 该 token 自己的在线设备数量限制，缺省(None)按缺省值 255 执行。它与系统级
//!   单 token 上限相互独立、互不联动，因此备份、恢复或换机时不必处理两者的关系。
//!
//! 落盘文件默认在程序目录下的 `white_tokens.yaml`，网页上的每次保存都会立即写盘，
//! 重启服务端后设置依然生效。首次运行且命令行带了 `--white-token` 时，用它初始化该文件。
//! 兼容旧格式：`tokens` 里直接写字符串，等价于「永久有效、允许中继、尚未启用」。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Duration, Local, NaiveDate};
use parking_lot::RwLock;
use serde::{Deserialize, Deserializer, Serialize};

/// 启用日期与到期日用的日期格式
pub const DATE_FMT: &str = "%Y-%m-%d";

fn default_relay() -> bool {
    true
}

/// 单条 token 记录
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TokenRecord {
    /// 组网 token
    pub token: String,
    /// 有效期(天)；0 表示永久有效
    #[serde(default)]
    pub valid_days: u16,
    /// 启用日期(YYYY-MM-DD)：该 token 首次注册成功当天由服务端写入；缺省表示尚未启用
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activate_date: Option<String>,
    /// 是否允许中继；缺省 true
    #[serde(default = "default_relay")]
    pub relay: bool,
    /// 该 token 自己的在线设备数量限制(1-255)；缺省(None)表示未单独设置，按 255 执行
    ///
    /// 与系统级单 token 上限互不影响：注册时先判系统级、再判本字段，任一超限即拒绝。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_online: Option<u16>,
}

impl TokenRecord {
    /// 新建一条记录：永久有效、允许中继、尚未启用、设备上限未单独设置(按 255 执行)
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: token.into(),
            valid_days: 0,
            activate_date: None,
            relay: true,
            max_online: None,
        }
    }

    /// 启用日期；缺失或格式不对时返回 None
    pub fn activate(&self) -> Option<NaiveDate> {
        self.activate_date
            .as_ref()
            .and_then(|s| NaiveDate::parse_from_str(s.trim(), DATE_FMT).ok())
    }

    /// 到期日 = 启用日期 + 有效期天数，为**最后可用日**：该日当天仍可注册，到该日 24:00
    /// （即次日 0 点）才失效 —— 对应「有效期不足 1 天也按 1 天算」的宽口径。
    ///
    /// 例如 1 天有效期、12-23 启用 → 到期 12-24：启用当天与到期日当天都能正常使用，
    /// 12-25 起才失效；30 天有效期、12-01 启用 → 到期 12-31。永久有效(0 天)或尚未启用时为 None。
    pub fn expire_date(&self) -> Option<NaiveDate> {
        if self.valid_days == 0 {
            return None;
        }
        self.activate()?
            .checked_add_signed(Duration::days(self.valid_days as i64))
    }

    /// 是否已过期；**到期日当天仍有效**，过了到期日（该日 24:00、即次日 0 点起）才算过期；
    /// 尚未启用或永久有效都不算过期
    pub fn expired(&self) -> bool {
        match self.expire_date() {
            Some(d) => Local::now().date_naive() > d,
            None => false,
        }
    }

    /// 有效期文字，供界面与日志显示
    pub fn days_text(&self) -> String {
        if self.valid_days == 0 {
            "永久".to_string()
        } else {
            format!("{} 天", self.valid_days)
        }
    }
}

/// 落盘结构
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WhiteTokenConfig {
    /// 是否启用白名单限制；false 表示不限制任何 token
    #[serde(default)]
    pub enabled: bool,
    /// 允许组网的 token 列表
    #[serde(default, deserialize_with = "de_tokens")]
    pub tokens: Vec<TokenRecord>,
}

/// 兼容旧格式：列表元素可以是 token 字符串，也可以是完整记录
#[derive(Deserialize)]
#[serde(untagged)]
enum TokenEntry {
    Plain(String),
    Rec(TokenRecord),
}

fn de_tokens<'de, D>(deserializer: D) -> Result<Vec<TokenRecord>, D::Error>
where
    D: Deserializer<'de>,
{
    let list = Vec::<TokenEntry>::deserialize(deserializer)?;
    let mut out: Vec<TokenRecord> = Vec::new();
    for entry in list {
        let mut rec = match entry {
            TokenEntry::Plain(s) => TokenRecord::new(s),
            TokenEntry::Rec(r) => r,
        };
        rec.token = rec.token.trim().to_string();
        if rec.token.is_empty() {
            continue;
        }
        out.push(rec);
    }
    Ok(out)
}

/// 批量导入的解析结果
#[derive(Clone, Debug, Default)]
pub struct ImportParse {
    /// 解析出的记录
    pub records: Vec<TokenRecord>,
    /// 被跳过的条目/行数
    pub skipped: usize,
}

#[derive(Clone)]
pub struct TokenStore {
    path: PathBuf,
    data: Arc<RwLock<WhiteTokenConfig>>,
}

impl TokenStore {
    /// 从文件加载（不存在或损坏时按“不限制”处理，不影响启动）
    pub fn new(path: PathBuf) -> Self {
        let data = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_yaml::from_str::<WhiteTokenConfig>(&text) {
                Ok(cfg) => cfg,
                Err(e) => {
                    log::warn!("token白名单文件解析失败(按不限制处理) {:?}: {}", path, e);
                    WhiteTokenConfig::default()
                }
            },
            Err(_) => WhiteTokenConfig::default(),
        };
        Self {
            path,
            data: Arc::new(RwLock::new(data)),
        }
    }

    /// 当前生效的白名单集合；None 表示不限制
    pub fn active(&self) -> Option<HashSet<String>> {
        let guard = self.data.read();
        if !guard.enabled {
            return None;
        }
        Some(guard.tokens.iter().map(|r| r.token.clone()).collect())
    }

    /// 该 token 是否允许组网
    pub fn allowed(&self, token: &str) -> bool {
        match self.active() {
            None => true,
            Some(set) => set.contains(token),
        }
    }

    /// 该 token 是否允许中继；没有记录时按允许处理
    pub fn relay_enabled(&self, token: &str) -> bool {
        let guard = self.data.read();
        guard
            .tokens
            .iter()
            .find(|r| r.token == token)
            .map(|r| r.relay)
            .unwrap_or(true)
    }

    /// 该 token 自己设置的在线设备数量限制；未单独设置返回 None（按缺省值 255 执行）
    pub fn max_online_of(&self, token: &str) -> Option<u16> {
        self.data
            .read()
            .tokens
            .iter()
            .find(|r| r.token == token)
            .and_then(|r| r.max_online)
    }

    /// 有效期校验：Ok 表示可以注册；Err 带原因（已过期）
    pub fn check_expiry(&self, token: &str) -> Result<(), String> {
        let guard = self.data.read();
        let Some(rec) = guard.tokens.iter().find(|r| r.token == token) else {
            return Ok(());
        };
        if rec.expired() {
            return Err(format!(
                "有效期{}，启用日期{}，到期日{}",
                rec.days_text(),
                rec.activate_date.clone().unwrap_or_else(|| "-".to_string()),
                rec.expire_date()
                    .map(|d| d.format(DATE_FMT).to_string())
                    .unwrap_or_else(|| "-".to_string())
            ));
        }
        Ok(())
    }

    /// 首次注册起算：为该 token 写入启用日期，返回是否发生了变化
    pub fn activate(&self, token: &str) -> bool {
        let today = Local::now().date_naive().format(DATE_FMT).to_string();
        let changed = {
            let mut guard = self.data.write();
            let mut changed = false;
            if let Some(rec) = guard.tokens.iter_mut().find(|r| r.token == token) {
                if rec.valid_days > 0 && rec.activate_date.is_none() {
                    rec.activate_date = Some(today);
                    changed = true;
                }
            }
            changed
        };
        if changed {
            self.flush();
        }
        changed
    }

    /// 读取当前设置
    pub fn get(&self) -> WhiteTokenConfig {
        self.data.read().clone()
    }

    /// 读取当前记录列表
    pub fn records(&self) -> Vec<TokenRecord> {
        self.data.read().tokens.clone()
    }

    /// 导出整份白名单设置为 YAML 文本，作为备份文件保存
    ///
    /// 内容就是落盘结构（`enabled` + `tokens`），每条记录含 token、有效期、
    /// 启用日期与中继开关，因此「备份」后可在另一台服务端用「恢复」原样导回。
    pub fn to_yaml(&self) -> String {
        match serde_yaml::to_string(&self.data.read().clone()) {
            Ok(text) => text,
            Err(e) => {
                log::warn!("token白名单序列化失败: {}", e);
                String::new()
            }
        }
    }

    /// 用备份文件里的记录整体覆盖 token 列表，白名单总开关保持不变
    ///
    /// 只替换列表，不动 `enabled`：备份文件里的开关值会被忽略，是否启用限制
    /// 仍由当前设置决定。
    pub fn restore_list(&self, records: Vec<TokenRecord>) {
        let enabled = self.data.read().enabled;
        self.save(enabled, records);
    }

    /// 删除一条 token 记录并立即落盘，白名单总开关保持不变
    ///
    /// 返回是否确实删掉了记录（本来不在列表里则返回 false）。
    /// 删掉记录只影响**后续注册**：已经在线的设备不会被自动断开，
    /// 需要由调用方（网页面板）另行把它们踢下线。
    pub fn remove(&self, token: &str) -> bool {
        let token = token.trim();
        if token.is_empty() {
            return false;
        }
        let changed = {
            let mut guard = self.data.write();
            let before = guard.tokens.len();
            guard.tokens.retain(|r| r.token != token);
            guard.tokens.len() != before
        };
        if changed {
            self.flush();
        }
        changed
    }

    /// 保存设置并立即落盘（去空白、按 token 去重并排序）
    ///
    /// 已有记录的启用日期一律**保留、不覆盖**：改成永久有效(0 天)也不清除它，
    /// 再改回非 0 天数时仍以原启用日期重算到期日；只有先 `remove` 掉该 token、
    /// 再保存同名 token，其启用日期才会重新为空（待下次注册时重新生成）。
    pub fn save(&self, enabled: bool, records: Vec<TokenRecord>) {
        let old = self.data.read().clone();
        let mut list: Vec<TokenRecord> = Vec::new();
        for mut r in records {
            r.token = r.token.trim().to_string();
            if r.token.is_empty() {
                continue;
            }
            if list.iter().any(|v| v.token == r.token) {
                continue;
            }
            // 启用日期一旦生成即固定不变，保存时只沿用、不覆盖：
            // 改成永久有效(0 天)也不清除它，再改回非 0 天数时仍按原启用日期重算到期日；
            // 只有先删除该 token 再重新添加同名 token，才会生成新的启用日期。
            if r.activate_date.is_none() {
                // 网页保存时不提交启用日期，沿用服务端已记录的值
                if let Some(prev) = old.tokens.iter().find(|p| p.token == r.token) {
                    r.activate_date = prev.activate_date.clone();
                }
            }
            list.push(r);
        }
        list.sort_by(|a, b| a.token.cmp(&b.token));
        {
            let mut guard = self.data.write();
            guard.enabled = enabled;
            guard.tokens = list;
        }
        self.flush();
    }

    /// 解析批量导入的内容：支持 YAML（整份配置文件或纯列表）与 CSV
    /// CSV 每行形如 `token[,有效期天数[,是否允许中继]]`，可带表头
    pub fn parse_import(text: &str, format: &str) -> ImportParse {
        let fmt = format.trim().to_ascii_lowercase();
        let mut parse = ImportParse::default();
        match fmt.as_str() {
            "csv" => parse_csv(text, &mut parse),
            "yaml" | "yml" => parse_yaml(text, &mut parse),
            _ => {
                // 自动识别：先按 YAML 试，没解析到记录再按 CSV
                parse_yaml(text, &mut parse);
                if parse.records.is_empty() {
                    parse = ImportParse::default();
                    parse_csv(text, &mut parse);
                }
            }
        }
        normalize(&mut parse.records);
        parse
    }

    /// 首次运行（文件不存在）且命令行给了 `--white-token` 时，用它初始化白名单文件
    pub fn init_from_args_if_absent(path: &Path, tokens: Option<Vec<String>>) {
        if path.exists() {
            return;
        }
        let tokens: Vec<TokenRecord> = tokens
            .unwrap_or_default()
            .into_iter()
            .map(|t| TokenRecord::new(t.trim().to_string()))
            .filter(|r| !r.token.is_empty())
            .collect();
        if tokens.is_empty() {
            return;
        }
        TokenStore::new(path.to_path_buf()).save(true, tokens);
        log::info!("已用 --white-token 初始化 token 白名单文件 {:?}", path);
    }

    fn flush(&self) {
        let cfg = self.data.read().clone();
        match serde_yaml::to_string(&cfg) {
            Ok(text) => {
                if let Err(e) = std::fs::write(&self.path, text) {
                    log::warn!("token白名单落盘失败 {:?}: {}", self.path, e);
                }
            }
            Err(e) => log::warn!("token白名单序列化失败: {}", e),
        }
    }
}

/// 纯增量合并：把 `add` 里的新 token 追加到 `list`
///
/// 只要 `add` 中出现已存在于 `list` 的 token，就整体拒绝并返回 Err，
/// **不做任何修改**——对应「导入只能增加 token，不能修改现有 token」。
pub fn merge_add_only(list: &mut Vec<TokenRecord>, add: Vec<TokenRecord>) -> Result<usize, String> {
    if let Some(dup) = add.iter().find(|r| list.iter().any(|v| v.token == r.token)) {
        return Err(format!(
            "导入内容中的 token「{}」已存在，整份导入已取消，未做任何改动",
            dup.token
        ));
    }
    let mut added = 0usize;
    for r in add {
        if list.iter().any(|v| v.token == r.token) {
            continue;
        }
        list.push(r);
        added += 1;
    }
    Ok(added)
}

/// 按 token 去重（保留先出现的），并去掉空白 token
fn normalize(records: &mut Vec<TokenRecord>) {
    let mut out: Vec<TokenRecord> = Vec::new();
    for mut r in records.drain(..) {
        r.token = r.token.trim().to_string();
        if r.token.is_empty() || out.iter().any(|v| v.token == r.token) {
            continue;
        }
        out.push(r);
    }
    *records = out;
}

/// YAML：整份配置文件或纯列表（元素为 token 字符串或完整记录）
fn parse_yaml(text: &str, out: &mut ImportParse) {
    if let Ok(cfg) = serde_yaml::from_str::<WhiteTokenConfig>(text) {
        if !cfg.tokens.is_empty() {
            out.records = cfg.tokens;
            return;
        }
    }
    match serde_yaml::from_str::<Vec<TokenEntry>>(text) {
        Ok(list) => {
            for entry in list {
                match entry {
                    TokenEntry::Plain(s) => out.records.push(TokenRecord::new(s)),
                    TokenEntry::Rec(r) => out.records.push(r),
                }
            }
        }
        Err(_) => out.skipped += 1,
    }
}

/// CSV：每行 `token[,有效期天数[,是否允许中继]]`
fn parse_csv(text: &str, out: &mut ImportParse) {
    let mut first = true;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cells: Vec<&str> = line.split(',').map(|c| c.trim()).collect();
        let head = cells.first().copied().unwrap_or("").to_ascii_lowercase();
        if first {
            first = false;
            // 跳过表头
            if matches!(head.as_str(), "token" | "卡密" | "卡号" | "密钥" | "token名称") {
                continue;
            }
        }
        let token = cells.first().copied().unwrap_or("").trim().to_string();
        if token.is_empty() {
            out.skipped += 1;
            continue;
        }
        let mut rec = TokenRecord::new(token);
        if let Some(v) = cells.get(1) {
            if !v.is_empty() {
                match v.parse::<u16>() {
                    Ok(n) => rec.valid_days = n,
                    Err(_) => {
                        out.skipped += 1;
                        continue;
                    }
                }
            }
        }
        if let Some(v) = cells.get(2) {
            if !v.is_empty() {
                rec.relay = parse_bool(v);
            }
        }
        out.records.push(rec);
    }
}

/// 中继开关的文字：0/false/no/off/否/关闭/禁止 视为关闭，其余按允许
fn parse_bool(v: &str) -> bool {
    !matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off" | "否" | "关闭" | "不允许" | "禁止" | "n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_plain_string_list() {
        let cfg: WhiteTokenConfig =
            serde_yaml::from_str("enabled: true\ntokens:\n- abc\n- def\n").unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.tokens.len(), 2);
        assert_eq!(cfg.tokens[0].token, "abc");
        assert!(cfg.tokens[0].relay);
        assert_eq!(cfg.tokens[0].valid_days, 0);
        assert!(cfg.tokens[0].activate_date.is_none());
    }

    #[test]
    fn record_with_relay_default() {
        let yaml = "enabled: true\ntokens:\n- token: abc\n  valid_days: 30\n- token: def\n  valid_days: 10\n  relay: false\n  activate_date: 2026-01-01\n";
        let cfg: WhiteTokenConfig = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.tokens[0].valid_days, 30);
        assert!(cfg.tokens[0].relay);
        assert_eq!(cfg.tokens[1].token, "def");
        assert!(!cfg.tokens[1].relay);
        assert_eq!(cfg.tokens[1].activate_date.as_deref(), Some("2026-01-01"));
    }

    #[test]
    fn csv_with_header_and_relay() {
        let text = "token,有效期天数,是否中继\nabc,30,1\ndef,,否\n,,\nxyz,abc,\n";
        let parse = TokenStore::parse_import(text, "csv");
        assert_eq!(parse.records.len(), 2);
        assert_eq!(parse.records[0].token, "abc");
        assert_eq!(parse.records[0].valid_days, 30);
        assert!(parse.records[0].relay);
        assert_eq!(parse.records[1].token, "def");
        assert_eq!(parse.records[1].valid_days, 0);
        assert!(!parse.records[1].relay);
        assert!(parse.skipped >= 2);
    }

    #[test]
    fn expire_from_activate_day() {
        let mut rec = TokenRecord::new("abc");
        rec.valid_days = 30;
        rec.activate_date = Some("2026-12-01".to_string());
        // 到期日 = 启用日 + 有效期天数 = 最后可用日（该日 24:00 才失效）
        assert_eq!(
            rec.expire_date().unwrap().format(DATE_FMT).to_string(),
            "2026-12-31"
        );

        // 1 天有效期：到期日 = 启用日 + 1，为最后可用日；到期日当天仍有效，过了该日才过期
        let today = Local::now().date_naive();
        let tomorrow = today.checked_add_signed(Duration::days(1)).unwrap();
        let mut one = TokenRecord::new("one");
        one.valid_days = 1;
        one.activate_date = Some(today.format(DATE_FMT).to_string());
        assert_eq!(
            one.expire_date().unwrap().format(DATE_FMT).to_string(),
            tomorrow.format(DATE_FMT).to_string()
        );
        assert!(!one.expired());

        // 昨天启用、1 天：到期日为今天，今天（到期日当天）依旧有效
        let yesterday = today.checked_add_signed(Duration::days(-1)).unwrap();
        let mut one_due = TokenRecord::new("one");
        one_due.valid_days = 1;
        one_due.activate_date = Some(yesterday.format(DATE_FMT).to_string());
        assert_eq!(
            one_due.expire_date().unwrap().format(DATE_FMT).to_string(),
            today.format(DATE_FMT).to_string()
        );
        assert!(!one_due.expired());

        // 前天启用、1 天：到期日为昨天，已过该日，才判为过期
        let before = today.checked_add_signed(Duration::days(-2)).unwrap();
        let mut one_due2 = TokenRecord::new("one");
        one_due2.valid_days = 1;
        one_due2.activate_date = Some(before.format(DATE_FMT).to_string());
        assert!(one_due2.expired());

        // 尚未启用不算过期
        let mut rec2 = TokenRecord::new("abc");
        rec2.valid_days = 30;
        assert!(!rec2.expired());
        // 永久有效不算过期
        let rec3 = TokenRecord::new("abc");
        assert!(!rec3.expired());
    }

    #[test]
    fn auto_detect_yaml_list() {
        let text = "- abc\n- def\n";
        let parse = TokenStore::parse_import(text, "");
        assert_eq!(parse.records.len(), 2);
        assert!(parse.records[1].relay);
    }

    #[test]
    fn activate_on_first_register_only() {
        let dir = std::env::temp_dir().join("vnts_token_activate_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("white_tokens.yaml");
        let store = TokenStore::new(path.clone());
        let mut a = TokenRecord::new("a");
        a.valid_days = 30;
        let mut b = TokenRecord::new("b");
        b.valid_days = 0; // 永久有效
        store.save(true, vec![a, b]);
        // 首次注册写入启用日期，第二次不再改动
        assert!(store.activate("a"));
        assert!(!store.activate("a"));
        // 永久有效的 token 不写启用日期，未知 token 也不报错
        assert!(!store.activate("b"));
        assert!(!store.activate("nope"));
        // 启用日期已落盘，且到期日 = 启用日 + 有效期天数（最后可用日）
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("activate_date"));
        let rec = store
            .records()
            .into_iter()
            .find(|r| r.token == "a")
            .unwrap();
        let expect = chrono::Local::now()
            .date_naive()
            .checked_add_signed(chrono::Duration::days(30))
            .unwrap();
        assert_eq!(rec.expire_date(), Some(expect));
        assert!(!rec.expired());
    }

    #[test]
    fn export_then_restore_keeps_list_and_switch() {
        let dir = std::env::temp_dir().join("vnts_token_backup_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("white_tokens.yaml");
        let store = TokenStore::new(path.clone());
        let mut a = TokenRecord::new("a");
        a.valid_days = 30;
        a.activate_date = Some("2026-12-01".to_string());
        store.save(true, vec![a]);

        // 导出的文本能被自己的解析器读回来，有效期与启用日期都在
        let text = store.to_yaml();
        let parse = TokenStore::parse_import(&text, "yaml");
        assert_eq!(parse.records.len(), 1);
        assert_eq!(parse.records[0].valid_days, 30);
        assert_eq!(parse.records[0].activate_date.as_deref(), Some("2026-12-01"));

        // 恢复只覆盖列表：条数、内容换成备份里的，开关保持当前值(true)
        let mut b = TokenRecord::new("b");
        b.valid_days = 7;
        store.restore_list(vec![b]);
        assert!(store.get().enabled);
        assert_eq!(store.records().len(), 1);
        assert_eq!(store.records()[0].token, "b");
        assert_eq!(store.records()[0].valid_days, 7);

        // 开关为 false 时恢复同样不改动开关
        store.save(false, vec![TokenRecord::new("c")]);
        store.restore_list(vec![TokenRecord::new("d")]);
        assert!(!store.get().enabled);
        assert_eq!(store.records()[0].token, "d");
    }

    #[test]
    fn activate_date_survives_permanent_and_restores_expire() {
        let dir = std::env::temp_dir().join("vnts_token_activate_keep_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("white_tokens.yaml");
        let store = TokenStore::new(path.clone());
        let mut a = TokenRecord::new("a");
        a.valid_days = 30;
        a.activate_date = Some("2026-01-01".to_string());
        store.save(true, vec![a]);
        assert_eq!(
            store.records()[0].activate_date.as_deref(),
            Some("2026-01-01")
        );

        // 改成永久有效：保存时不再清除启用日期（页面提交时该字段为空）
        let mut recs = store.records();
        recs[0].valid_days = 0;
        recs[0].activate_date = None;
        store.save(true, recs);
        assert_eq!(store.records()[0].valid_days, 0);
        assert_eq!(
            store.records()[0].activate_date.as_deref(),
            Some("2026-01-01")
        );
        assert_eq!(store.records()[0].expire_date(), None);

        // 再改回非 0 天数：沿用原启用日期重新算出到期日（启用日 + 有效期天数）
        let mut recs = store.records();
        recs[0].valid_days = 30;
        recs[0].activate_date = None;
        store.save(true, recs);
        let rec = &store.records()[0];
        assert_eq!(rec.activate_date.as_deref(), Some("2026-01-01"));
        assert_eq!(
            rec.expire_date().unwrap().format(DATE_FMT).to_string(),
            "2026-01-31"
        );

        // 删除并落盘后重新添加同名 token：启用日期重新为空，待下次注册时重新生成
        assert!(store.remove("a"));
        store.save(true, vec![TokenRecord::new("a")]);
        assert!(store.records()[0].activate_date.is_none());
    }

    #[test]
    fn max_online_round_trips_with_record() {
        let dir = std::env::temp_dir().join("vnts_token_max_online_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("white_tokens.yaml");
        {
            let store = TokenStore::new(path.clone());
            let mut a = TokenRecord::new("a");
            a.max_online = Some(8);
            store.save(true, vec![a, TokenRecord::new("b")]);
        }
        // 重新加载：单条上限随记录落盘，未设置的仍为 None（按缺省值 255 执行）
        let store = TokenStore::new(path.clone());
        assert_eq!(store.max_online_of("a"), Some(8));
        assert_eq!(store.max_online_of("b"), None);
        assert_eq!(store.max_online_of("没有这个token"), None);
        // 导出文本带着单条上限，改有效期等其它属性时不会被丢掉
        let text = store.to_yaml();
        assert!(text.contains("max_online: 8"));
        let mut records = store.records();
        for r in records.iter_mut() {
            r.valid_days = 3;
        }
        store.save(true, records);
        assert_eq!(store.max_online_of("a"), Some(8));
    }

    #[test]
    fn add_only_rejects_on_any_existing_token() {
        let mut list = vec![TokenRecord::new("a")];
        // 备份/导入内容里只要出现已存在的 token，就整体拒绝且不改动现有列表
        let add = vec![TokenRecord::new("b"), TokenRecord::new("a")];
        assert!(merge_add_only(&mut list, add).is_err());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].token, "a");

        // 全是新 token 时正常追加，返回新增条数
        assert_eq!(
            merge_add_only(&mut list, vec![TokenRecord::new("b"), TokenRecord::new("x")])
                .unwrap(),
            2
        );
        assert_eq!(list.len(), 3);
    }

    #[test]
    fn remove_token_keeps_switch() {
        let dir = std::env::temp_dir().join("vnts_token_remove_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("white_tokens.yaml");
        let store = TokenStore::new(path);
        let mut a = TokenRecord::new("a");
        a.valid_days = 30;
        store.save(true, vec![a, TokenRecord::new("b")]);
        // 删掉一条：列表少一条，白名单总开关保持不变
        assert!(store.remove("a"));
        assert!(store.get().enabled);
        assert_eq!(store.records().len(), 1);
        assert_eq!(store.records()[0].token, "b");
        // 本来不在列表里的 token 返回 false，且列表不变
        assert!(!store.remove("zzz"));
        assert_eq!(store.records().len(), 1);
    }
}
