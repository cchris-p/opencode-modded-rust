use std::collections::HashMap;
use std::hash::Hash;

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

pub fn fuzzy_match(query: &str, target: &str) -> Option<i32> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some(0);
    }

    let pattern = Pattern::parse(trimmed, CaseMatching::Ignore, Normalization::Smart);
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut utf32_buf = Vec::new();
    pattern
        .score(Utf32Str::new(target, &mut utf32_buf), &mut matcher)
        .map(|score| score.min(i32::MAX as u32) as i32)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CommandCategory {
    Session,
    ModelAgent,
    Display,
    Navigation,
    System,
    Prompt,
}

#[derive(Clone, Debug)]
pub struct SlashCommand {
    pub name: String,
    pub aliases: Vec<String>,
    pub title: String,
    pub description: String,
    pub category: CommandCategory,
    pub keybind: Option<String>,
    pub suggested: bool,
    pub action: CommandAction,
}

#[derive(Clone, Debug)]
pub enum CommandAction {
    // Session
    NewSession,
    ListSessions,
    ShareSession,
    UnshareSession,
    RenameSession,
    ForkSession,
    MessageActions,
    CompactSession,
    Timeline,
    Undo,
    Redo,
    CopySession,
    ExportSession,
    SessionChildFirst,
    SessionParent,
    SessionChildCycle,
    SessionChildCycleReverse,
    // Model/Agent
    SwitchModel,
    SwitchAgent,
    ManageMcp,
    CycleVariant,
    // Display
    SwitchTheme,
    ToggleAppearance,
    ShowStatus,
    ViewStatus,
    ShowHelp,
    ExternalEditor,
    ToggleTimestamps,
    ToggleThinking,
    ToggleToolCalls,
    ToggleToolDetails,
    ToggleTerminalOutput,
    ToggleDensity,
    ToggleSemanticHighlight,
    ToggleHeader,
    ToggleScrollbar,
    ScrollToBottom,
    ToggleSidebar,
    ToggleMcp,
    ToggleTips,
    TogglePrompt,
    ToggleCommandPalette,
    // Navigation
    OpenSettings,
    OpenSessionList,
    SwitchSession,
    OpenModelList,
    OpenAgentList,
    OpenMcpList,
    OpenThemeList,
    OpenStash,
    OpenSkills,
    // Prompt
    SubmitPrompt,
    ClearPrompt,
    PasteClipboard,
    CopyPrompt,
    CutPrompt,
    HistoryPrevious,
    HistoryNext,
    PromptStashPush,
    PromptStashList,
    PromptSkillList,
    // Skills
    InsertSkill(String),
    // System
    CheckForUpdates,
    Exit,
    Detach,
}

pub struct CommandRegistry {
    commands: HashMap<String, SlashCommand>,
    by_category: HashMap<CommandCategory, Vec<String>>,
}

impl CommandRegistry {
    pub fn new() -> Self {
        let mut registry = Self {
            commands: HashMap::new(),
            by_category: HashMap::new(),
        };
        registry.register_all();
        registry
    }

    fn register(&mut self, cmd: SlashCommand) {
        let name = cmd.name.clone();
        self.commands.insert(name.clone(), cmd.clone());

        self.by_category
            .entry(cmd.category.clone())
            .or_insert_with(Vec::new)
            .push(name);

        for alias in &cmd.aliases {
            self.commands.insert(alias.clone(), cmd.clone());
        }
    }

    fn register_all(&mut self) {
        self.register(SlashCommand {
            name: "/new".to_string(),
            aliases: vec!["/clear".to_string()],
            title: "New Session".to_string(),
            description: "Start a new conversation".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: true,
            action: CommandAction::NewSession,
        });

        self.register(SlashCommand {
            name: "/sessions".to_string(),
            aliases: vec!["/resume".to_string(), "/continue".to_string()],
            title: "Switch Session".to_string(),
            description: "Switch to another session".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: true,
            action: CommandAction::OpenSessionList,
        });

        self.register(SlashCommand {
            name: "/share".to_string(),
            aliases: vec![],
            title: "Share Session".to_string(),
            description: "Generate a shareable link".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::ShareSession,
        });

        self.register(SlashCommand {
            name: "/unshare".to_string(),
            aliases: vec![],
            title: "Unshare Session".to_string(),
            description: "Revoke sharing link".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::UnshareSession,
        });

        self.register(SlashCommand {
            name: "/rename".to_string(),
            aliases: vec![],
            title: "Rename Session".to_string(),
            description: "Rename current session".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::RenameSession,
        });

        self.register(SlashCommand {
            name: "/fork".to_string(),
            aliases: vec![],
            title: "Fork Session".to_string(),
            description: "Create a fork from a message".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::ForkSession,
        });

        self.register(SlashCommand {
            name: "/actions".to_string(),
            aliases: vec!["/message".to_string(), "/message-actions".to_string()],
            title: "Message Actions".to_string(),
            description: "Jump to, revert, copy, or fork a selected message".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::MessageActions,
        });

        self.register(SlashCommand {
            name: "/compact".to_string(),
            aliases: vec!["/summarize".to_string()],
            title: "Compact Session".to_string(),
            description: "Summarize and compress session history".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::CompactSession,
        });

        self.register(SlashCommand {
            name: "/timeline".to_string(),
            aliases: vec![],
            title: "Timeline".to_string(),
            description: "Navigate to a message in timeline".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::Timeline,
        });

        self.register(SlashCommand {
            name: "/undo".to_string(),
            aliases: vec![],
            title: "Undo".to_string(),
            description: "Revert last message".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::Undo,
        });

        self.register(SlashCommand {
            name: "/redo".to_string(),
            aliases: vec![],
            title: "Redo".to_string(),
            description: "Restore reverted message".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::Redo,
        });

        self.register(SlashCommand {
            name: "/copy".to_string(),
            aliases: vec![],
            title: "Copy Session".to_string(),
            description: "Copy session to clipboard".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::CopySession,
        });

        self.register(SlashCommand {
            name: "/export".to_string(),
            aliases: vec![],
            title: "Export Session".to_string(),
            description: "Export session as markdown".to_string(),
            category: CommandCategory::Session,
            keybind: None,
            suggested: false,
            action: CommandAction::ExportSession,
        });

        self.register(SlashCommand {
            name: "/models".to_string(),
            aliases: vec![],
            title: "Switch Model".to_string(),
            description: "Choose a different model".to_string(),
            category: CommandCategory::ModelAgent,
            keybind: Some("ctrl_m".to_string()),
            suggested: true,
            action: CommandAction::OpenModelList,
        });

        self.register(SlashCommand {
            name: "/agents".to_string(),
            aliases: vec![],
            title: "Switch Agent".to_string(),
            description: "Choose a different agent".to_string(),
            category: CommandCategory::ModelAgent,
            keybind: None,
            suggested: false,
            action: CommandAction::OpenAgentList,
        });

        self.register(SlashCommand {
            name: "/mcps".to_string(),
            aliases: vec![],
            title: "Manage MCP".to_string(),
            description: "Manage MCP servers".to_string(),
            category: CommandCategory::ModelAgent,
            keybind: None,
            suggested: false,
            action: CommandAction::OpenMcpList,
        });

        self.register(SlashCommand {
            name: "/settings".to_string(),
            aliases: vec!["/provider".to_string(), "/connect".to_string()],
            title: "Open Provider Settings".to_string(),
            description: "Open the authoritative provider setup screen".to_string(),
            category: CommandCategory::Navigation,
            keybind: None,
            suggested: true,
            action: CommandAction::OpenSettings,
        });

        self.register(SlashCommand {
            name: "/themes".to_string(),
            aliases: vec![],
            title: "Switch Theme".to_string(),
            description: "Choose a color theme".to_string(),
            category: CommandCategory::Display,
            keybind: Some("ctrl_t".to_string()),
            suggested: true,
            action: CommandAction::OpenThemeList,
        });

        self.register(SlashCommand {
            name: "/status".to_string(),
            aliases: vec![],
            title: "Status".to_string(),
            description: "Show system status".to_string(),
            category: CommandCategory::System,
            keybind: None,
            suggested: false,
            action: CommandAction::ShowStatus,
        });

        self.register(SlashCommand {
            name: "/help".to_string(),
            aliases: vec!["/commands".to_string()],
            title: "Help".to_string(),
            description: "Show help and shortcuts".to_string(),
            category: CommandCategory::System,
            keybind: Some("f1".to_string()),
            suggested: true,
            action: CommandAction::ShowHelp,
        });

        self.register(SlashCommand {
            name: "/editor".to_string(),
            aliases: vec![],
            title: "External Editor".to_string(),
            description: "Open in external editor".to_string(),
            category: CommandCategory::System,
            keybind: None,
            suggested: false,
            action: CommandAction::ExternalEditor,
        });

        self.register(SlashCommand {
            name: "/update".to_string(),
            aliases: vec!["/upgrade".to_string()],
            title: "Check for Updates".to_string(),
            description: "Check for and install a newer ORT release".to_string(),
            category: CommandCategory::System,
            keybind: Some("ctrl_g".to_string()),
            suggested: false,
            action: CommandAction::CheckForUpdates,
        });

        self.register(SlashCommand {
            name: "/exit".to_string(),
            aliases: vec!["/quit".to_string(), "/q".to_string()],
            title: "Exit".to_string(),
            description: "Exit the application".to_string(),
            category: CommandCategory::System,
            keybind: Some("ctrl_c".to_string()),
            suggested: true,
            action: CommandAction::Exit,
        });

        self.register(SlashCommand {
            name: "/detach".to_string(),
            aliases: vec![],
            title: "Detach".to_string(),
            description: "Exit TUI and leave local server running".to_string(),
            category: CommandCategory::System,
            keybind: None,
            suggested: false,
            action: CommandAction::Detach,
        });

        self.register(SlashCommand {
            name: "/timestamps".to_string(),
            aliases: vec!["/toggle-timestamps".to_string()],
            title: "Toggle Timestamps".to_string(),
            description: "Show/hide message timestamps".to_string(),
            category: CommandCategory::Display,
            keybind: None,
            suggested: false,
            action: CommandAction::ToggleTimestamps,
        });

        self.register(SlashCommand {
            name: "/tips.toggle".to_string(),
            aliases: vec!["/tips".to_string()],
            title: "Toggle Tips".to_string(),
            description: "Show/hide home page tips".to_string(),
            category: CommandCategory::Display,
            keybind: None,
            suggested: false,
            action: CommandAction::ToggleTips,
        });

        self.register(SlashCommand {
            name: "/prompt".to_string(),
            aliases: vec!["/prompt.toggle".to_string()],
            title: "Hide prompt".to_string(),
            description: "Show/hide the session prompt box".to_string(),
            category: CommandCategory::Display,
            keybind: None,
            suggested: false,
            action: CommandAction::TogglePrompt,
        });

        self.register(SlashCommand {
            name: "/thinking".to_string(),
            aliases: vec!["/toggle-thinking".to_string()],
            title: "Toggle Thinking".to_string(),
            description: "Show/hide thinking blocks".to_string(),
            category: CommandCategory::Display,
            keybind: None,
            suggested: false,
            action: CommandAction::ToggleThinking,
        });

        self.register(SlashCommand {
            name: "/tool-calls".to_string(),
            aliases: vec!["/tools".to_string(), "/toggle-tools".to_string()],
            title: "Toggle Tool Calls".to_string(),
            description: "Show/hide tool call blocks".to_string(),
            category: CommandCategory::Display,
            keybind: None,
            suggested: false,
            action: CommandAction::ToggleToolCalls,
        });

        self.register(SlashCommand {
            name: "/terminal-output".to_string(),
            aliases: vec!["/output".to_string(), "/toggle-output".to_string()],
            title: "Toggle Terminal Output".to_string(),
            description: "Show/hide terminal command output".to_string(),
            category: CommandCategory::Display,
            keybind: None,
            suggested: false,
            action: CommandAction::ToggleTerminalOutput,
        });

        self.register(SlashCommand {
            name: "/density".to_string(),
            aliases: vec!["/toggle-density".to_string()],
            title: "Toggle Density".to_string(),
            description: "Switch between compact and cozy message layout".to_string(),
            category: CommandCategory::Display,
            keybind: None,
            suggested: false,
            action: CommandAction::ToggleDensity,
        });

        self.register(SlashCommand {
            name: "/highlight".to_string(),
            aliases: vec!["/toggle-highlight".to_string(), "/semantic".to_string()],
            title: "Toggle Semantic Highlight".to_string(),
            description: "Enable/disable semantic highlighting of paths, errors, commands"
                .to_string(),
            category: CommandCategory::Display,
            keybind: None,
            suggested: false,
            action: CommandAction::ToggleSemanticHighlight,
        });

        self.register(SlashCommand {
            name: "/sidebar".to_string(),
            aliases: vec![],
            title: "Toggle Sidebar".to_string(),
            description: "Show/hide sidebar".to_string(),
            category: CommandCategory::Display,
            keybind: Some("ctrl_b".to_string()),
            suggested: false,
            action: CommandAction::ToggleSidebar,
        });

        self.register(SlashCommand {
            name: "/header".to_string(),
            aliases: vec![],
            title: "Toggle Header".to_string(),
            description: "Show/hide session header".to_string(),
            category: CommandCategory::Display,
            keybind: None,
            suggested: false,
            action: CommandAction::ToggleHeader,
        });

        self.register(SlashCommand {
            name: "/scrollbar".to_string(),
            aliases: vec![],
            title: "Toggle Scrollbar".to_string(),
            description: "Show/hide session scrollbar".to_string(),
            category: CommandCategory::Display,
            keybind: None,
            suggested: false,
            action: CommandAction::ToggleScrollbar,
        });

        self.register(SlashCommand {
            name: "/bottom".to_string(),
            aliases: vec!["/scroll-bottom".to_string(), "/jump-bottom".to_string()],
            title: "Scroll to Bottom".to_string(),
            description: "Scroll the chat to the latest message".to_string(),
            category: CommandCategory::Navigation,
            keybind: None,
            suggested: false,
            action: CommandAction::ScrollToBottom,
        });

        self.register(SlashCommand {
            name: "/command".to_string(),
            aliases: vec!["/cmd".to_string(), "/palette".to_string()],
            title: "Command Palette".to_string(),
            description: "Open command palette".to_string(),
            category: CommandCategory::Navigation,
            keybind: Some("ctrl_p".to_string()),
            suggested: true,
            action: CommandAction::ToggleCommandPalette,
        });

        self.register(SlashCommand {
            name: "/stash".to_string(),
            aliases: vec![],
            title: "Prompt Stash".to_string(),
            description: "Save current prompt to stash".to_string(),
            category: CommandCategory::Prompt,
            keybind: None,
            suggested: false,
            action: CommandAction::OpenStash,
        });

        self.register(SlashCommand {
            name: "/skills".to_string(),
            aliases: vec![],
            title: "Skills".to_string(),
            description: "Browse available skills".to_string(),
            category: CommandCategory::Navigation,
            keybind: None,
            suggested: false,
            action: CommandAction::OpenSkills,
        });
    }

    pub fn get(&self, name: &str) -> Option<&SlashCommand> {
        self.commands.get(name)
    }

    pub fn search(&self, query: &str) -> Vec<&SlashCommand> {
        let mut scored_by_name: HashMap<String, (&SlashCommand, i32)> = HashMap::new();

        for cmd in self.commands.values() {
            let name_score = fuzzy_match(query, &cmd.name);
            let alias_score = cmd
                .aliases
                .iter()
                .filter_map(|a| fuzzy_match(query, a))
                .max();
            let title_score = fuzzy_match(query, &cmd.title);
            let Some(best) = name_score
                .into_iter()
                .chain(alias_score)
                .chain(title_score)
                .max()
            else {
                continue;
            };

            scored_by_name
                .entry(cmd.name.clone())
                .and_modify(|entry| {
                    if best > entry.1 {
                        *entry = (cmd, best);
                    }
                })
                .or_insert((cmd, best));
        }

        let mut scored: Vec<(&SlashCommand, i32)> = scored_by_name.into_values().collect();

        scored.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| b.0.suggested.cmp(&a.0.suggested))
        });

        scored.into_iter().map(|(cmd, _)| cmd).collect()
    }

    pub fn get_by_category(&self, category: &CommandCategory) -> Vec<&SlashCommand> {
        self.by_category
            .get(category)
            .map(|names| {
                names
                    .iter()
                    .filter_map(|name| self.commands.get(name))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn all_commands(&self) -> Vec<&SlashCommand> {
        let mut seen = std::collections::HashSet::new();
        self.commands
            .values()
            .filter(|cmd| seen.insert(cmd.name.clone()))
            .collect()
    }

    pub fn suggested_commands(&self) -> Vec<&SlashCommand> {
        self.all_commands()
            .into_iter()
            .filter(|cmd| cmd.suggested)
            .collect()
    }
}

impl Default for CommandRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{CommandAction, CommandRegistry};

    #[test]
    fn search_deduplicates_commands_with_aliases() {
        let registry = CommandRegistry::new();

        let matching: Vec<_> = registry
            .search("resume")
            .into_iter()
            .filter(|cmd| matches!(cmd.action, CommandAction::OpenSessionList))
            .collect();

        assert_eq!(matching.len(), 1);
    }

    #[test]
    fn session_suggestions_do_not_expose_hotkey_hints() {
        let registry = CommandRegistry::new();

        let new_session = registry.get("/new").expect("/new command should exist");
        let switch_session = registry
            .get("/sessions")
            .expect("/sessions command should exist");

        assert_eq!(new_session.title, "New Session");
        assert!(new_session.keybind.is_none());
        assert_eq!(switch_session.title, "Switch Session");
        assert!(switch_session.keybind.is_none());
    }

    #[test]
    fn update_command_resolves_to_update_check() {
        let registry = CommandRegistry::new();

        let primary = registry.get("/update").expect("/update should exist");
        let alias = registry
            .get("/upgrade")
            .expect("/upgrade alias should exist");

        assert!(matches!(primary.action, CommandAction::CheckForUpdates));
        assert!(matches!(alias.action, CommandAction::CheckForUpdates));
    }

    #[test]
    fn prompt_toggle_command_and_alias_resolve_to_toggle_prompt() {
        let registry = CommandRegistry::new();

        let primary = registry
            .get("/prompt")
            .expect("/prompt command should exist");
        let alias = registry
            .get("/prompt.toggle")
            .expect("/prompt.toggle alias should exist");

        assert!(matches!(primary.action, CommandAction::TogglePrompt));
        assert!(matches!(alias.action, CommandAction::TogglePrompt));
    }

    #[test]
    fn provider_settings_surface_exactly_one_entry() {
        let registry = CommandRegistry::new();

        for query in ["provider", "settings", "connect"] {
            let matches: Vec<_> = registry
                .search(query)
                .into_iter()
                .filter(|cmd| cmd.title == "Open Provider Settings")
                .collect();

            assert_eq!(
                matches.len(),
                1,
                "query `{query}` should surface exactly one provider settings entry"
            );
        }

        let connect = registry
            .get("/connect")
            .expect("/connect should remain a discoverable alias");
        assert!(
            matches!(connect.action, CommandAction::OpenSettings),
            "/connect should route into Settings > Provider"
        );
        assert_eq!(connect.title, "Open Provider Settings");
    }
}
