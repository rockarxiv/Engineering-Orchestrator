//! rust/W8.md P2a: the forge's pull requests — the `gh`/`glab` runner every forge call goes
//! through, the text a pull request opens with, opening one for an item, and replying on one —
//! and the two builtins that run them, answered under `pack-developer`.

pub mod body;
pub mod builtins;
pub mod cli;
pub mod errors;
pub mod open_for_item;
pub mod open_pull_request;
pub mod reply;
pub mod template;
