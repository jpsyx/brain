use super::{BodyVisitor, RawCall, TypeFact};

impl BodyVisitor<'_, '_> {
    pub(super) fn is_controller_issuance(
        &self,
        owner: &TypeFact,
        call: &syn::ExprMethodCall,
    ) -> bool {
        matches!(
            self.caller.as_str(),
            "crate::tui::app_brain::receiver::launch::preparing::issue_receiver_spawn"
                | "crate::tui::app_brain::receiver::recovery_launch::preparing::issue_recovery_spawn"
        ) && owner.all_variants(|fact| fact.agent_controller && !fact.borrowed)
            && self
                .scope
                .method_call_target_scoped(
                    "crate::agent::controller::AgentController",
                    &call.method.to_string(),
                    &self.lexical,
                )
                .as_deref()
                == Some("crate::agent::controller::AgentController::issue_spawn")
            && matches!(call.receiver.as_ref(), syn::Expr::Path(path) if path.path.is_ident("controller"))
            && call.turbofish.is_none()
            && call.args.len() == 1
            && call.args.first().is_some_and(|argument| {
                matches!(argument, syn::Expr::Path(path) if path.path.is_ident("prepared"))
                    && self.expression_fact(argument).all_variants(|fact| {
                        fact.canonical.as_deref()
                            == Some("crate::agent::controller::preparation::PreparedLaunch")
                            && !fact.borrowed
                    })
            })
    }

    // Classify the call only. The graph still visits both wrappers and their shared body.
    pub(super) fn is_controller_stop(&self, owner: &TypeFact, call: &syn::ExprMethodCall) -> bool {
        const CONTROLLER: &str = "crate::agent::controller::AgentController";
        if !owner.all_variants(|fact| fact.agent_controller) {
            return false;
        }
        let target = self.scope.method_call_target_scoped(
            CONTROLLER,
            &call.method.to_string(),
            &self.lexical,
        );
        match target.as_deref() {
            Some("crate::agent::controller::AgentController::shutdown_interactive") => {
                call.args.is_empty()
            }
            Some("crate::agent::controller::AgentController::shutdown_with") => {
                let immediate = match self.caller.as_str() {
                    "crate::agent::controller::AgentController::shutdown" => false,
                    "crate::agent::controller::AgentController::shutdown_interactive" => true,
                    _ => return false,
                };
                matches!(call.receiver.as_ref(), syn::Expr::Path(path) if path.path.is_ident("self"))
                    && call.args.len() == 1
                    && matches!(call.args.first(), Some(syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Bool(mode), .. })) if mode.value == immediate)
            }
            Some(step) => self.is_controller_stop_step(step, call),
            None => false,
        }
    }

    // Each private step has one place in the stop and must pass on the stop's own mode.
    fn is_controller_stop_step(&self, step: &str, call: &syn::ExprMethodCall) -> bool {
        let operation = |path: &str| {
            path.strip_prefix("crate::agent::controller::AgentController::")
                .map(str::to_owned)
        };
        let (Some(caller), Some(step)) = (operation(&self.caller), operation(step)) else {
            return false;
        };
        let passes_mode = match (caller.as_str(), step.as_str()) {
            ("shutdown_with", "stop_agent" | "release_custody")
            | ("stop_agent" | "release_custody", "retain_bundle") => true,
            ("stop_agent" | "retain_bundle", "mark_bundle_pending") => false,
            _ => return false,
        };
        matches!(call.receiver.as_ref(), syn::Expr::Path(path) if path.path.is_ident("self"))
            && if passes_mode {
                matches!(call.args.last(), Some(syn::Expr::Path(path)) if path.path.is_ident("immediate"))
            } else {
                call.args.is_empty()
            }
    }

    // The crash harness can pause a recorded start. Production supplies no socket.
    pub(super) fn is_opt_in_spawn_gate(&self, target: Option<&str>, call: &syn::ExprCall) -> bool {
        if self.caller != "crate::agent::controller::preparation::Preparation::spawn"
            || target != Some("crate::agent::controller::ownership::wait_at_test_spawn_gate")
            || call.args.len() != 1
        {
            return false;
        }
        let Some(syn::Expr::Call(get)) = call.args.first() else {
            return false;
        };
        matches!(get.func.as_ref(), syn::Expr::Path(path)
            if self.scope.call_target_scoped(path, &self.lexical).as_deref() == Some("std::env::var_os"))
            && get.args.len() == 1
            && matches!(get.args.first(), Some(syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(key), .. }))
                if key.value() == "BRAIN_TEST_SPAWN_GATE")
    }

    pub(super) fn record_call(
        &mut self,
        owner: &TypeFact,
        target: Option<String>,
        method: Option<&syn::ExprMethodCall>,
    ) {
        const LIVE_TUIS: &str = "crate::server::control::client::ServerClient::live_tuis";
        if target.as_deref() == Some(LIVE_TUIS)
            && !(self.caller == "crate::command::server::receiver::enablement::status_of"
                && owner.server_control_client
                && method.is_some_and(|call| {
                    call.args.len() == 1
                        && matches!(call.args.first(), Some(syn::Expr::Field(field))
                            if matches!(&field.member, syn::Member::Named(name) if name == "generation"))
                }))
        {
            self.violations.push("registration probe outside receiver status".to_owned());
        }
        // Keep the projection itself reachable. Only the exact outbound request crosses into IO.
        if self.caller == LIVE_TUIS
            && target.as_deref() == Some("crate::server::control::client::ServerClient::request")
            && method.is_some_and(|call| self.is_registration_request(call))
        {
            return;
        }
        self.calls.push(RawCall {
            exact_target: self.scope.receiver_reachable_target(owner, target),
        });
    }

    fn is_registration_request(&self, call: &syn::ExprMethodCall) -> bool {
        let mut inputs = self.signature.inputs.iter();
        let (Some(syn::FnArg::Receiver(receiver)), Some(syn::FnArg::Typed(parameter)), None) =
            (inputs.next(), inputs.next(), inputs.next())
        else {
            return false;
        };
        let Some(syn::Expr::Reference(message)) = call.args.first() else {
            return false;
        };
        let syn::Expr::Struct(request) = message.expr.as_ref() else {
            return false;
        };
        receiver.reference.is_some()
            && receiver.mutability.is_none()
            && self
                .scope
                .type_fact_scoped(&parameter.ty, &self.lexical)
                .sole_canonical()
                == Some("crate::server::lifecycle::state::ServerGeneration")
            && matches!(call.receiver.as_ref(), syn::Expr::Path(path) if path.path.is_ident("self"))
            && call.args.len() == 1
            && self.scope.resolve_path_scoped(&request.path, &self.lexical)
                == "crate::server::control::protocol::ControlRequest::LiveTuis"
            && request.rest.is_none()
            && request.fields.len() == 1
            && matches!(request.fields.first(), Some(syn::FieldValue {member: syn::Member::Named(name), colon_token: None, ..}) if name == "generation")
    }
}
