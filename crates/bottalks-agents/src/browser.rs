use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserAgentSpec {
    pub machine: &'static str,
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub label: &'static str,
    pub origin: &'static str,
    pub route: &'static str,
    pub harness: &'static str,
}

pub const BROWSER_AGENTS: &[BrowserAgentSpec] = &[
    BrowserAgentSpec {
        machine: "dots-ego",
        name: "닷츠 - ChatGPT Dots",
        aliases: &["닷츠"],
        label: "ChatGPT Dots (Ego Browser)",
        origin: "https://chatgpt.com",
        route: "/dots",
        harness: "dots",
    },
    BrowserAgentSpec {
        machine: "duet-ego",
        name: "듀엣 - Claude Duet",
        aliases: &[],
        label: "Claude Duet (Ego Browser)",
        origin: "https://claude.ai",
        route: "/duet",
        harness: "duet",
    },
];

pub fn find_browser_agent(machine: &str) -> Option<&'static BrowserAgentSpec> {
    BROWSER_AGENTS.iter().find(|a| a.machine == machine)
}

pub fn is_browser_agent(machine: &str) -> bool {
    find_browser_agent(machine).is_some()
}
