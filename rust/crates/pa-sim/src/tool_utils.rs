//! `shared/src/office/toolUtils.ts`: tool names from status strings, and the provider's tool
//! taxonomy. The taxonomy was a module-global in TypeScript (set from the `providerCapabilities`
//! message); here it is a value the engine owns, so two rooms cannot disagree through a global.

use std::collections::HashSet;

/// `STATUS_TO_TOOL`, in the object's own order — `Searching` precedes `Searching web`, so a web
/// search status maps to `Grep`, exactly as the original does.
const STATUS_TO_TOOL: [(&str, &str); 9] = [
    ("Reading", "Read"),
    ("Searching", "Grep"),
    ("Globbing", "Glob"),
    ("Fetching", "WebFetch"),
    ("Searching web", "WebSearch"),
    ("Writing", "Write"),
    ("Editing", "Edit"),
    ("Running", "Bash"),
    ("Task", "Task"),
];

/// `extractToolName`.
pub fn extract_tool_name(status: &str) -> Option<String> {
    for (prefix, tool) in STATUS_TO_TOOL {
        if status.starts_with(prefix) {
            return Some(tool.to_owned());
        }
    }
    let first = status
        .split(|c: char| c.is_whitespace() || c == ':')
        .next()
        .unwrap_or("");
    (!first.is_empty()).then(|| first.to_owned())
}

/// `providerCaps`: which tools show the reading animation, and which spawn a sub-agent.
#[derive(Clone, Debug, Default)]
pub struct ProviderCapabilities {
    pub reading_tools: HashSet<String>,
    pub subagent_tool_names: HashSet<String>,
}

impl ProviderCapabilities {
    /// `setProviderCapabilities`.
    pub fn new(reading_tools: &[&str], subagent_tool_names: &[&str]) -> ProviderCapabilities {
        ProviderCapabilities {
            reading_tools: reading_tools.iter().map(|s| (*s).to_owned()).collect(),
            subagent_tool_names: subagent_tool_names.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    /// `isReadingToolName`.
    pub fn is_reading_tool_name(&self, name: Option<&str>) -> bool {
        name.is_some_and(|n| self.reading_tools.contains(n))
    }

    /// `isSubagentToolName`.
    pub fn is_subagent_tool_name(&self, name: Option<&str>) -> bool {
        name.is_some_and(|n| self.subagent_tool_names.contains(n))
    }
}
