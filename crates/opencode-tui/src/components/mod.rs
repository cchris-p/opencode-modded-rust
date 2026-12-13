use ratatui::style::{Modifier, Style};

use crate::theme::Theme;

mod context_usage;
mod dialog;
mod dialogs;
mod diff;
mod home;
mod markdown;
mod memory_banner;
mod message_palette;
mod permission;
mod prompt;
mod question;
mod revert_card;
pub mod semantic_highlight;
mod session;
mod session_message;
mod session_text;
mod session_tool;
mod settings;
mod sidebar;
mod slash_command;
mod spinner;
mod toast;
mod todo_item;

/// High-visibility style for the focused row in menus and list pickers.
pub fn selection_style(theme: &Theme) -> Style {
    Style::default()
        .fg(theme.selection_foreground())
        .bg(theme.selection_background())
        .add_modifier(Modifier::BOLD)
}

/// Leading marker for a focused row, so selection is clear even without color.
pub const SELECTION_MARKER: &str = "▸ ";

pub use dialog::Dialog;
pub use dialogs::{
    Agent, AgentSelectDialog, AlertDialog, CommandPalette, ForkDialog, ForkEntry, HelpDialog,
    McpDialog, McpItem, MessageAction, MessageActionItem, MessageActionsDialog, Model,
    ModelSelectDialog, PromptStashDialog, Provider, ProviderDialog, ProviderStatus,
    SessionDeleteState, SessionExportDialog, SessionItem, SessionListDialog, SessionRenameDialog,
    SkillListDialog, StashItem, StatusDialog, StatusLine, Tag, TagDialog, TextEdit,
    ThemeListDialog, ThemeOption, TimelineDialog, TimelineEntry, UpdateDialog,
};
pub use diff::{DiffLine, DiffLineType, DiffMode, DiffView};
pub use home::HomeView;
pub use markdown::{CodeBlock, MarkdownBlock, MarkdownRenderer};
pub use memory_banner::{desired_height as memory_banner_height, render as render_memory_banner};
pub use permission::{PermissionAction, PermissionPrompt, PermissionRequest, PermissionType};
pub use prompt::{Prompt, PromptStashEntry};
pub use question::{QuestionOption, QuestionPrompt, QuestionRequest, QuestionType};
pub use session::SessionView;
pub use settings::{
    ollama_base_url_patch, provider_selection_patch, SettingsInputMode, SettingsView,
};
pub use sidebar::Sidebar;
pub use slash_command::SlashCommandPopup;
pub use spinner::{KnightRiderSpinner, Spinner, SpinnerMode, TaskKind};
pub use toast::{Toast, ToastVariant};
pub use todo_item::TodoItem;
