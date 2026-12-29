use bottalks_core::config::ReleaseBrand;
use regex::Regex;
use rust_embed::RustEmbed;
use std::sync::OnceLock;

#[derive(RustEmbed)]
#[folder = "../../assets/"]
pub struct EmbeddedAssets;

pub const UI_CHAT_HTML: &str = include_str!("../../../ui-chat.html");
pub const UI_OLD_HTML: &str = include_str!("../../../ui.html");
pub const SW_JS: &str = include_str!("../../../sw.js");
pub const RELEASE_JSON: &str = include_str!("../../../release.json");

pub fn release_brand() -> ReleaseBrand {
    serde_json::from_str(RELEASE_JSON).unwrap_or_default()
}

pub fn app_names() -> (String, String) {
    let brand = release_brand();
    let ko = if !brand.display_name.trim().is_empty() {
        brand.display_name
    } else {
        "봇톡스(BotTalkS)".to_string()
    };
    let en = if !brand.display_name_en.trim().is_empty() {
        brand.display_name_en
    } else {
        "BotTalks".to_string()
    };
    (ko, en)
}

pub fn html_escape_attr(val: &str) -> String {
    val.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

pub fn render_ui_html(old_ui: bool) -> String {
    let (ko, en) = app_names();
    let tmpl = if old_ui { UI_OLD_HTML } else { UI_CHAT_HTML };
    tmpl.replace("%BOTTALKS_RUNTIME%", "rust")
        .replace("%BOTTALKS_NAME_KO%", &html_escape_attr(&ko))
        .replace("%BOTTALKS_NAME_EN%", &html_escape_attr(&en))
}

pub fn is_allowed_js_asset(name: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(?:selfchat(?:outbox|push|media|composer|preview)?|roomscheduler|chatscroll|agentation|campfire|t3|dev-center|locales)\.js$")
            .unwrap()
    })
    .is_match(name)
}

pub fn is_allowed_image_asset(name: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z]+\.(png|svg)$").unwrap())
        .is_match(name)
}
