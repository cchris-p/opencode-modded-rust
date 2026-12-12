//! Qwen tool-reliability shim set: activation, registry records, kill switches,
//! and firing counters.
//!
//! These shims compensate for weak local Qwen tool-calling (BUG-095/BUG-096).
//! Activation is the temporary `qwen*` model-class predicate; the schema-flatten
//! and tool-call-repair shims are gated on it while the repetition guard is
//! universal. The predicate is explicitly temporary: activation moves to the
//! capability-profile store when `FUTURE-PROOFING-003` lands.

use std::sync::atomic::{AtomicU64, Ordering};

/// Shim-registry identifier: flatten a top-level tool-schema union.
pub const SKILL_SCHEMA_FLATTEN: &str = "skill-schema-flatten";
/// Shim-registry identifier: repair an empty/`{}` skill call into an actionable
/// list-and-return response.
pub const TOOL_CALL_REPAIR: &str = "tool-call-repair";
/// Shim-registry identifier: cross-step identical-tool-call breaker.
pub const REPETITION_GUARD: &str = "repetition-guard";

/// `ToolContext.extra` key used to tell the `skill` tool whether the repair shim
/// is active for this turn.
pub const TOOL_CALL_REPAIR_CONTEXT_KEY: &str = "shim.tool-call-repair";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shim {
    SkillSchemaFlatten,
    ToolCallRepair,
    RepetitionGuard,
}

impl Shim {
    pub const ALL: [Shim; 3] = [
        Shim::SkillSchemaFlatten,
        Shim::ToolCallRepair,
        Shim::RepetitionGuard,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Shim::SkillSchemaFlatten => SKILL_SCHEMA_FLATTEN,
            Shim::ToolCallRepair => TOOL_CALL_REPAIR,
            Shim::RepetitionGuard => REPETITION_GUARD,
        }
    }

    /// Environment kill switch. Default is enabled; `0`/`false`/`off`/`no`
    /// disables the shim at runtime.
    pub const fn kill_switch_env(self) -> &'static str {
        match self {
            Shim::SkillSchemaFlatten => "OPENCODE_SHIM_SKILL_SCHEMA_FLATTEN",
            Shim::ToolCallRepair => "OPENCODE_SHIM_TOOL_CALL_REPAIR",
            Shim::RepetitionGuard => "OPENCODE_SHIM_REPETITION_GUARD",
        }
    }

    fn index(self) -> usize {
        match self {
            Shim::SkillSchemaFlatten => 0,
            Shim::ToolCallRepair => 1,
            Shim::RepetitionGuard => 2,
        }
    }
}

/// One shim-registry record (`wiki/harness-substrate.md`, "Shim registry").
#[derive(Debug, Clone, Copy)]
pub struct ShimRecord {
    /// Shim name and owner.
    pub name: &'static str,
    pub owner: &'static str,
    /// Trigger condition.
    pub trigger: &'static str,
    /// Cost per firing.
    pub cost: &'static str,
    /// Runtime kill switch.
    pub kill_switch: &'static str,
    /// Retirement criterion.
    pub retirement: &'static str,
    /// Owning board item.
    pub board_item: &'static str,
    /// Related follow-up / migration item.
    pub related: &'static str,
}

pub const SHIM_REGISTRY: [ShimRecord; 3] = [
    ShimRecord {
        name: SKILL_SCHEMA_FLATTEN,
        owner: "opencode-tool",
        trigger: "qwen* model class; every tool-definition build applies the pass",
        cost: "one shallow scan of each tool schema per provider request (negligible)",
        kill_switch: "OPENCODE_SHIM_SKILL_SCHEMA_FLATTEN=0",
        retirement: "retire when the Qwen class no longer emits top-level-union tool args; delete the pass and this record",
        board_item: "BUG-095",
        related: "FUTURE-PROOFING-019 activates/registers it; FUTURE-PROOFING-003 moves activation to profile data",
    },
    ShimRecord {
        name: TOOL_CALL_REPAIR,
        owner: "opencode-tool",
        trigger: "qwen* model class; a `skill` call with an empty/missing name",
        cost: "one skill discovery + list rendering per repaired call",
        kill_switch: "OPENCODE_SHIM_TOOL_CALL_REPAIR=0",
        retirement: "retire when the Qwen class supplies a skill name on the first call; delete the list-and-return branch",
        board_item: "BUG-095",
        related: "FUTURE-PROOFING-019 activates/registers it; FUTURE-PROOFING-003 moves activation to profile data",
    },
    ShimRecord {
        name: REPETITION_GUARD,
        owner: "opencode-session",
        trigger: "universal; 3 identical (tool, canonical input) calls in a row",
        cost: "one canonical JSON string per executed call; no provider round-trip saved on trip",
        kill_switch: "OPENCODE_SHIM_REPETITION_GUARD=0",
        retirement: "retire when no supported model repeats an identical call to the threshold; keep the operator kill switch",
        board_item: "BUG-096",
        related: "FUTURE-PROOFING-019 activates/registers it; FUTURE-PROOFING-003 moves activation to profile data",
    },
];

static FIRING_COUNTS: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

/// Record one firing and log it so a zero-firing shim is visible.
pub fn record_firing(shim: Shim) {
    let count = FIRING_COUNTS[shim.index()].fetch_add(1, Ordering::Relaxed) + 1;
    tracing::info!(shim = shim.name(), count, "Tool-reliability shim fired");
}

/// Read a shim's process-lifetime firing count.
pub fn firing_count(shim: Shim) -> u64 {
    FIRING_COUNTS[shim.index()].load(Ordering::Relaxed)
}

fn parse_kill_switch(value: Option<&str>) -> bool {
    match value {
        Some(value) => !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        ),
        None => true,
    }
}

/// Whether a shim is enabled at runtime (absent means enabled).
pub fn shim_enabled(shim: Shim) -> bool {
    let value = std::env::var(shim.kill_switch_env()).ok();
    parse_kill_switch(value.as_deref())
}

/// The temporary model-class predicate for the Qwen tool-reliability shim set.
///
/// Matches `qwen*` on the resolved model id (after any provider prefix), or a
/// provider id `qwen`. This is the only model-id policy in the shim set and is
/// flagged for capability-profile migration.
pub fn is_qwen_model_class(provider_id: &str, model_id: &str) -> bool {
    let model = model_id
        .rsplit('/')
        .next()
        .unwrap_or(model_id)
        .trim()
        .to_ascii_lowercase();
    model.starts_with("qwen") || provider_id.eq_ignore_ascii_case("qwen")
}

/// Which shims are active for one resolved provider/model pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShimActivation {
    pub qwen_class: bool,
    pub skill_schema_flatten: bool,
    pub tool_call_repair: bool,
    pub repetition_guard: bool,
}

impl ShimActivation {
    /// Resolve activation from the runtime env kill switches.
    pub fn for_model(provider_id: &str, model_id: &str) -> Self {
        Self::for_model_with(provider_id, model_id, shim_enabled)
    }

    /// Resolve activation with an injected kill-switch predicate (tests).
    pub fn for_model_with(
        provider_id: &str,
        model_id: &str,
        enabled: impl Fn(Shim) -> bool,
    ) -> Self {
        let qwen_class = is_qwen_model_class(provider_id, model_id);
        Self {
            qwen_class,
            skill_schema_flatten: qwen_class && enabled(Shim::SkillSchemaFlatten),
            tool_call_repair: qwen_class && enabled(Shim::ToolCallRepair),
            repetition_guard: enabled(Shim::RepetitionGuard),
        }
    }
}

pub fn activation_for(provider_id: &str, model_id: &str) -> ShimActivation {
    ShimActivation::for_model(provider_id, model_id)
}

/// Remove a top-level `anyOf`/`oneOf`/`allOf` union from a tool parameter
/// object in place. Returns whether a union was removed.
pub fn flatten_tool_schema(parameters: &mut serde_json::Value) -> bool {
    let Some(object) = parameters.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    for key in ["anyOf", "oneOf", "allOf"] {
        if object.remove(key).is_some() {
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qwen_predicate_matches_qwen_and_rejects_other_classes() {
        assert!(is_qwen_model_class("ollama", "qwen3:30b"));
        assert!(is_qwen_model_class("ollama", "Qwen3:30b"));
        assert!(is_qwen_model_class("openrouter", "Qwen/Qwen2.5-72B"));
        assert!(is_qwen_model_class("qwen", "qwen-max"));
        assert!(!is_qwen_model_class("deepseek", "deepseek-v4.1-flash"));
        assert!(!is_qwen_model_class("openai", "gpt-4.1"));
    }

    #[test]
    fn qwen_class_gates_schema_and_repair_but_guard_is_universal() {
        let qwen = ShimActivation::for_model_with("ollama", "qwen3:30b", |_| true);
        assert!(qwen.qwen_class);
        assert!(qwen.skill_schema_flatten);
        assert!(qwen.tool_call_repair);
        assert!(qwen.repetition_guard);

        let other = ShimActivation::for_model_with("deepseek", "deepseek-v4.1-flash", |_| true);
        assert!(!other.qwen_class);
        assert!(!other.skill_schema_flatten);
        assert!(!other.tool_call_repair);
        assert!(other.repetition_guard);
    }

    #[test]
    fn kill_switch_disables_each_shim() {
        let disabled = ShimActivation::for_model_with("ollama", "qwen3:30b", |_| false);
        assert!(!disabled.skill_schema_flatten);
        assert!(!disabled.tool_call_repair);
        assert!(!disabled.repetition_guard);

        assert!(!parse_kill_switch(Some("0")));
        assert!(!parse_kill_switch(Some("false")));
        assert!(!parse_kill_switch(Some("off")));
        assert!(!parse_kill_switch(Some("no")));
        assert!(parse_kill_switch(Some("1")));
        assert!(parse_kill_switch(None));
    }

    #[test]
    fn firing_counter_increments() {
        let before = firing_count(Shim::ToolCallRepair);
        record_firing(Shim::ToolCallRepair);
        assert_eq!(firing_count(Shim::ToolCallRepair), before + 1);
    }

    #[test]
    fn flatten_removes_only_top_level_unions() {
        let mut schema = serde_json::json!({
            "type": "object",
            "properties": {"name": {"type": "string"}},
            "anyOf": [{"required": ["name"]}]
        });
        assert!(flatten_tool_schema(&mut schema));
        assert!(schema.get("anyOf").is_none());
        assert!(schema.get("required").is_none());
        assert!(!flatten_tool_schema(&mut schema));
    }

    #[test]
    fn every_shim_has_a_complete_registry_record() {
        for shim in Shim::ALL {
            let record = SHIM_REGISTRY
                .iter()
                .find(|record| record.name == shim.name())
                .expect("every shim must be registered");
            for field in [
                record.name,
                record.owner,
                record.trigger,
                record.cost,
                record.kill_switch,
                record.retirement,
                record.board_item,
                record.related,
            ] {
                assert!(!field.trim().is_empty(), "registry field must not be empty");
            }
            assert!(
                record.kill_switch.starts_with(shim.kill_switch_env()),
                "registry kill switch must name {}",
                shim.kill_switch_env()
            );
        }
    }
}
