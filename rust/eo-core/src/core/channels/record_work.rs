//! `record:work` (`record/serveRecord.ts`'s `serveWork`, EO-324, EO-796): another device asking
//! this process, as its record, for work. The record's scheduler is the running supervisor's
//! (`offerWork`, the same guards, caps and pack contributions a dispatch of its own would meet),
//! so the offers are asked of it; what is answered is each offer's dispatch on the wire, with its
//! lease.

use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::checks::RecordWork;
use super::commands::field;
use super::live::LiveSupervisor;
use crate::core::store::Outcome;
use crate::core::supervisor::seams::LocalFuture;

/// `asWire(lease)`.
fn as_wire(lease: &Value) -> Value {
    json!({
        "itemId": field(lease, "itemId"),
        "deviceId": field(lease, "deviceId"),
        "grantedAt": field(lease, "grantedAt"),
        "expiresAt": field(lease, "expiresAt"),
    })
}

/// One offer as `RecordOfferSchema` holds it.
fn on_the_wire(offer: &Value) -> Value {
    let dispatch = field(offer, "dispatch");
    let agent = field(dispatch, "agent");
    let mut wire = Map::new();
    wire.insert(
        "itemId".into(),
        field(field(dispatch, "item"), "id").clone(),
    );
    wire.insert("stepId".into(), field(dispatch, "stepId").clone());
    wire.insert("action".into(), field(dispatch, "action").clone());
    let present = !agent.is_null() && agent.is_object();
    wire.insert(
        "agentId".into(),
        if present {
            field(agent, "id").clone()
        } else {
            Value::Null
        },
    );
    if present {
        wire.insert("agentName".into(), field(agent, "name").clone());
        wire.insert("agentKind".into(), field(agent, "role").clone());
    }
    wire.insert("lease".into(), as_wire(field(offer, "lease")));
    Value::Object(wire)
}

/// `serveWork(context, payload)`.
pub fn serve_work(
    supervisor: Rc<dyn LiveSupervisor>,
    input: RecordWork,
) -> LocalFuture<Outcome<Value>> {
    let offering = supervisor.offer_work(&input.device_id, input.capacity, &input.blocked_runtimes);
    Box::pin(async move {
        let offers = offering.await?;
        Ok(json!({ "offers": offers.iter().map(on_the_wire).collect::<Vec<_>>() }))
    })
}
