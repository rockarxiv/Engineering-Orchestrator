//! The catalogue a client reads (`mcpHost/catalog.ts`, `guides.ts`, `server.ts`'s instructions),
//! as `mcpHost/catalogData.ts` writes it out: `catalog.json`, beside this file, held to the
//! TypeScript byte for byte by `catalogData.test.ts`. Tool descriptions and JSON schemas are what
//! a model reads, so they are taken, never rebuilt (CORE.md rule 6).
//!
//! And the gate over it (`gate.ts`): which tools an audience is offered, and whether the
//! destructive ones are.

use std::sync::OnceLock;

use serde_json::Value;

/// Which of EO's two listeners a client reached (`McpAudience`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Admin,
    External,
}

impl Audience {
    pub fn name(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::External => "external",
        }
    }
}

pub struct Tool {
    /// The entry exactly as `tools/list` answers it.
    pub listed: Value,
    pub name: String,
    /// `kind === "read"`: a read tool takes the narrowing parameters (`withNarrowing`).
    pub read: bool,
    pub dangerous: bool,
    pub admin_only: bool,
    pub person_only: bool,
    pub external_only: bool,
    /// `ToolSpec.list`: where a read tool's main list sits in its answer (M1b's host reads it).
    pub list: Option<String>,
    /// `ToolSpec.channels`: every channel the tool may reach.
    pub channels: Vec<String>,
}

pub struct Guide {
    pub name: String,
    pub title: String,
    pub description: String,
    pub body: String,
}

pub struct Catalog {
    pub external_name: String,
    pub admin_name: String,
    pub instructions: String,
    pub tools: Vec<Tool>,
    pub guides: Vec<Guide>,
}

const TEXT: &str = include_str!("catalog.json");

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// The catalogue, read once.
pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let data: Value = serde_json::from_str(TEXT).unwrap_or(Value::Null);
        let tools = data["tools"]
            .as_array()
            .map(|tools| {
                tools
                    .iter()
                    .map(|tool| Tool {
                        listed: tool["listed"].clone(),
                        name: text(&tool["listed"], "name"),
                        read: tool["kind"] == "read",
                        dangerous: tool["kind"] == "dangerous",
                        admin_only: flag(tool, "adminOnly"),
                        person_only: flag(tool, "personOnly"),
                        external_only: flag(tool, "externalOnly"),
                        list: tool["list"].as_str().map(str::to_owned),
                        channels: tool["channels"]
                            .as_array()
                            .map(|channels| {
                                channels
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_owned)
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let guides = data["guides"]
            .as_array()
            .map(|guides| {
                guides
                    .iter()
                    .map(|guide| Guide {
                        name: text(guide, "name"),
                        title: text(guide, "title"),
                        description: text(guide, "description"),
                        body: text(guide, "body"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Catalog {
            external_name: text(&data["names"], "external"),
            admin_name: text(&data["names"], "admin"),
            instructions: text(&data, "instructions"),
            tools,
            guides,
        }
    })
}

impl Tool {
    /// `toolAllowed`: a destructive tool only behind the switch.
    pub fn allowed(&self, dangerous_operations: bool) -> bool {
        !self.dangerous || dangerous_operations
    }

    /// `toolOffered`: the admin listener offers neither a person's tools nor the outside
    /// client's; the external one offers no admin-only tool.
    pub fn offered(&self, audience: Audience) -> bool {
        match audience {
            Audience::Admin => !self.person_only && !self.external_only,
            Audience::External => !self.admin_only,
        }
    }
}

impl Catalog {
    /// The tool a client named, by its name in `tools/list`.
    pub fn named(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.name == name)
    }

    /// `toolsFor(dangerousOperations, audience)`, in the catalogue's order.
    pub fn tools_for(
        &self,
        dangerous_operations: bool,
        audience: Audience,
    ) -> impl Iterator<Item = &Tool> {
        self.tools
            .iter()
            .filter(move |tool| tool.allowed(dangerous_operations) && tool.offered(audience))
    }
}
