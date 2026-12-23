//! The Wasm boundary: JSON in and out, state, parameters and model calls.
//!
//! Started from the `sakana module new` shim; it adds the goal kept in module
//! state and the `/goal` command.

use crate::bindings;
use crate::bindings::sakanacode::middleware::host;
use crate::bindings::Guest;
use crate::goal::Goal;
use crate::protocol::MiddlewareAction;
use crate::protocol::MiddlewareEventEnvelope;
use crate::protocol::SlashCommandsResponse;
use crate::Parameters;

struct Component;

impl Guest for Component {
    fn handle(event_json: String) -> String {
        let event: MiddlewareEventEnvelope = match serde_json::from_str(&event_json) {
            Ok(event) => event,
            Err(error) => {
                host::log("warn", &format!("goal: invalid event: {error}"));
                return response("", Vec::new());
            }
        };
        let parameters: Parameters =
            serde_json::from_str(&host::parameters()).unwrap_or_else(|error| {
                host::log("warn", &format!("goal: invalid parameters: {error}"));
                Parameters::default()
            });
        // The host starts a module with an empty state, which holds no goal.
        let saved: Option<Goal> = serde_json::from_str(&host::get_state()).unwrap_or_default();
        let mut goal = saved.clone();
        let actions = crate::handle(&event, &mut goal, &parameters, host::simple_call_llm);
        if goal != saved {
            let state = serde_json::to_string(&goal).expect("a goal is always serializable");
            host::set_state(&state);
        }
        response(&event.invocation_id, actions)
    }

    fn slash_commands(_context_json: String) -> String {
        serde_json::to_string(&SlashCommandsResponse {
            commands: crate::commands(),
        })
        .expect("commands are always serializable")
    }
}

fn response(invocation_id: &str, actions: Vec<MiddlewareAction>) -> String {
    serde_json::json!({
        "plugin_api": "sakanacode.middleware.v0",
        "invocation_id": invocation_id,
        "actions": actions,
    })
    .to_string()
}

bindings::export!(Component with_types_in bindings);
