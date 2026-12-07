use std::collections::{BTreeSet, HashSet};

use syn::visit::Visit;
use syn::{Expr, ExprCall, ExprMethodCall, Pat, Stmt};

use super::syntax::{
    ChainInfo, Terminal, expr_is_brain_path, expr_mentions_inherit, extract_command_new_chain,
    extract_var_command_chain, is_var_path, peel_result_wrappers, single_pat_ident,
};

pub(super) fn audit_source(
    label: &str,
    source: &str,
    const_aliases: &BTreeSet<String>,
) -> Vec<String> {
    let parsed = syn::parse_file(source)
        .unwrap_or_else(|error| panic!("parse {label} for stdin audit: {error}"));
    let mut auditor = FileAuditor {
        label,
        const_aliases,
        brain_var_stack: vec![BTreeSet::new()],
        handled_news: HashSet::new(),
        violations: Vec::new(),
    };
    auditor.visit_file(&parsed);
    auditor.violations
}

struct FileAuditor<'a> {
    label: &'a str,
    const_aliases: &'a BTreeSet<String>,
    brain_var_stack: Vec<BTreeSet<String>>,
    handled_news: HashSet<*const ExprCall>,
    violations: Vec<String>,
}

impl FileAuditor<'_> {
    fn current_brain_vars(&self) -> &BTreeSet<String> {
        self.brain_var_stack.last().expect("non-empty scope stack")
    }

    fn check_local_chain(
        &mut self,
        pat: &Pat,
        chain: &ChainInfo<'_>,
        remaining_stmts: &[Stmt],
        local_brain_vars: &BTreeSet<String>,
    ) {
        match chain.terminal {
            Some(Terminal::Output) => {}
            Some(Terminal::Spawn | Terminal::Status) => {
                if chain.targets_brain && !chain.has_stdin {
                    self.violations.push(format!(
                        "{}: spawned `brain` command leaves stdin inherited",
                        self.label
                    ));
                }
            }
            None => {
                if let Some(var_name) = single_pat_ident(pat) {
                    let usage = inspect_local_command(
                        &var_name,
                        remaining_stmts,
                        self.const_aliases,
                        local_brain_vars,
                    );
                    let targets_brain = chain.targets_brain || usage.targets_brain;
                    let has_stdin = chain.has_stdin || usage.has_stdin;
                    if targets_brain
                        && !has_stdin
                        && (usage.has_non_output_use || !usage.has_output_call)
                    {
                        self.violations.push(format!(
                            "{}: `brain` command `{var_name}` escapes or spawns without setting `.stdin(...)`",
                            self.label
                        ));
                    }
                } else if chain.targets_brain && !chain.has_stdin {
                    self.violations.push(format!(
                        "{}: `brain` command leaves stdin inherited",
                        self.label
                    ));
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for FileAuditor<'_> {
    fn visit_block(&mut self, block: &'ast syn::Block) {
        let mut scope = self.current_brain_vars().clone();
        self.brain_var_stack.push(scope.clone());
        for (index, stmt) in block.stmts.iter().enumerate() {
            match stmt {
                Stmt::Local(local) => {
                    let Some(init) = &local.init else {
                        continue;
                    };
                    let peeled = peel_result_wrappers(&init.expr);
                    if let Some(chain) =
                        extract_command_new_chain(peeled, self.const_aliases, &scope)
                    {
                        self.handled_news.insert(std::ptr::from_ref(chain.new_call));
                        self.check_local_chain(
                            &local.pat,
                            &chain,
                            &block.stmts[index + 1..],
                            &scope,
                        );
                    } else if let Some(var_name) = single_pat_ident(&local.pat)
                        && expr_is_brain_path(&init.expr, self.const_aliases, &scope)
                    {
                        scope.insert(var_name);
                        *self.brain_var_stack.last_mut().expect("scope") = scope.clone();
                    }
                    self.visit_expr(&init.expr);
                    if let Some((_, diverge)) = &init.diverge {
                        self.visit_expr(diverge);
                    }
                }
                Stmt::Expr(expr, _) => self.visit_expr(expr),
                Stmt::Item(item) => self.visit_item(item),
                Stmt::Macro(_) => {}
            }
        }
        self.brain_var_stack.pop();
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let peeled = peel_result_wrappers(expr);
        if let Some(chain) =
            extract_command_new_chain(peeled, self.const_aliases, self.current_brain_vars())
            && self.handled_news.insert(std::ptr::from_ref(chain.new_call))
            && chain.targets_brain
            && !chain.has_stdin
            && !matches!(chain.terminal, Some(Terminal::Output))
        {
            self.violations.push(format!(
                "{}: `brain` command leaves stdin inherited",
                self.label
            ));
        }
        syn::visit::visit_expr(self, expr);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if call.method == "stdin" && call.args.iter().any(expr_mentions_inherit) {
            self.violations.push(format!(
                "{}: explicit `.stdin(Stdio::inherit())` lets a child read the terminal",
                self.label
            ));
        }
        syn::visit::visit_expr_method_call(self, call);
    }
}

#[derive(Default)]
struct LocalCommandUsage {
    targets_brain: bool,
    has_stdin: bool,
    has_output_call: bool,
    has_non_output_use: bool,
}

fn inspect_local_command(
    var_name: &str,
    stmts: &[Stmt],
    const_aliases: &BTreeSet<String>,
    local_brain_vars: &BTreeSet<String>,
) -> LocalCommandUsage {
    struct VarUsageVisitor<'a> {
        var_name: &'a str,
        const_aliases: &'a BTreeSet<String>,
        local_brain_vars: &'a BTreeSet<String>,
        usage: LocalCommandUsage,
    }

    impl VarUsageVisitor<'_> {
        fn visit_stmt_in_scope(&mut self, stmt: &Stmt, unconditional: bool) -> bool {
            match stmt {
                Stmt::Local(local) => {
                    if let Some(init) = &local.init {
                        self.visit_expr(&init.expr);
                        if let Some((_, diverge)) = &init.diverge {
                            self.visit_expr(diverge);
                        }
                    }
                    single_pat_ident(&local.pat).as_deref() == Some(self.var_name)
                }
                Stmt::Expr(expr, semi) => {
                    let peeled = peel_result_wrappers(expr);
                    if let Some(chain) = extract_var_command_chain(
                        peeled,
                        self.var_name,
                        self.const_aliases,
                        self.local_brain_vars,
                    ) {
                        self.usage.targets_brain |= chain.targets_brain;
                        if unconditional && chain.has_stdin {
                            self.usage.has_stdin = true;
                        }
                        match chain.terminal {
                            Some(Terminal::Output) => self.usage.has_output_call = true,
                            Some(Terminal::Spawn | Terminal::Status) => {
                                self.usage.has_non_output_use = true;
                            }
                            None if semi.is_none() => self.usage.has_non_output_use = true,
                            None => {}
                        }
                        return false;
                    }
                    self.visit_expr(expr);
                    false
                }
                Stmt::Item(_) | Stmt::Macro(_) => false,
            }
        }
    }

    impl<'ast> Visit<'ast> for VarUsageVisitor<'_> {
        fn visit_block(&mut self, block: &'ast syn::Block) {
            for stmt in &block.stmts {
                // Conditional `.stdin(...)` inside a nested block does not cover all paths.
                if self.visit_stmt_in_scope(stmt, false) {
                    break;
                }
            }
        }

        fn visit_expr(&mut self, expr: &'ast Expr) {
            let peeled = peel_result_wrappers(expr);
            if let Some(chain) = extract_var_command_chain(
                peeled,
                self.var_name,
                self.const_aliases,
                self.local_brain_vars,
            ) {
                self.usage.targets_brain |= chain.targets_brain;
                match chain.terminal {
                    Some(Terminal::Output) => self.usage.has_output_call = true,
                    Some(Terminal::Spawn | Terminal::Status) | None => {
                        self.usage.has_non_output_use = true;
                    }
                }
                return;
            }
            if is_var_path(expr, self.var_name) {
                self.usage.has_non_output_use = true;
                return;
            }
            syn::visit::visit_expr(self, expr);
        }
    }

    let mut visitor = VarUsageVisitor {
        var_name,
        const_aliases,
        local_brain_vars,
        usage: LocalCommandUsage::default(),
    };
    for stmt in stmts {
        if visitor.visit_stmt_in_scope(stmt, true) {
            break;
        }
    }
    visitor.usage
}
