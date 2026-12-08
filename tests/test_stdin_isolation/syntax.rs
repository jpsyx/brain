use std::collections::BTreeSet;
use std::path::PathBuf;

use syn::parse::Parser as _;
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{Expr, ExprCall, ExprMethodCall, Pat, Token};

const BRAIN_BIN_ENV: &str = "CARGO_BIN_EXE_brain";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Terminal {
    Output,
    Spawn,
    Status,
}

pub(super) struct ChainInfo<'a> {
    pub(super) new_call: &'a ExprCall,
    pub(super) targets_brain: bool,
    pub(super) has_stdin: bool,
    pub(super) terminal: Option<Terminal>,
}

pub(super) struct VarChain {
    pub(super) targets_brain: bool,
    pub(super) has_stdin: bool,
    pub(super) terminal: Option<Terminal>,
}

pub(super) fn collect_brain_const_aliases(files: &[(PathBuf, String)]) -> BTreeSet<String> {
    struct AliasFinder(BTreeSet<String>);

    impl<'ast> Visit<'ast> for AliasFinder {
        fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
            if expr_is_brain_path(&item.expr, &BTreeSet::new(), &BTreeSet::new()) {
                self.0.insert(item.ident.to_string());
            }
            syn::visit::visit_item_const(self, item);
        }

        fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
            if expr_is_brain_path(&item.expr, &BTreeSet::new(), &BTreeSet::new()) {
                self.0.insert(item.ident.to_string());
            }
            syn::visit::visit_item_static(self, item);
        }
    }

    let mut finder = AliasFinder(BTreeSet::new());
    for (_, source) in files {
        if source.contains(BRAIN_BIN_ENV)
            && let Ok(parsed) = syn::parse_file(source)
        {
            finder.visit_file(&parsed);
        }
    }
    finder.0
}

pub(super) fn extract_var_command_chain(
    expr: &Expr,
    var_name: &str,
    const_aliases: &BTreeSet<String>,
    local_brain_vars: &BTreeSet<String>,
) -> Option<VarChain> {
    let mut methods = Vec::new();
    let mut cursor = expr;
    while let Expr::MethodCall(call) = cursor {
        methods.push(call);
        cursor = &call.receiver;
    }
    if methods.is_empty() || !is_var_path(cursor, var_name) {
        return None;
    }
    methods.reverse();
    let (targets_brain, has_stdin, terminal) =
        summarize_methods(&methods, const_aliases, local_brain_vars)?;
    Some(VarChain {
        targets_brain,
        has_stdin,
        terminal,
    })
}

pub(super) fn extract_command_new_chain<'a>(
    expr: &'a Expr,
    const_aliases: &BTreeSet<String>,
    local_brain_vars: &BTreeSet<String>,
) -> Option<ChainInfo<'a>> {
    let mut methods = Vec::new();
    let mut cursor = expr;
    while let Expr::MethodCall(call) = cursor {
        methods.push(call);
        cursor = &call.receiver;
    }
    let Expr::Call(new_call) = cursor else {
        return None;
    };
    if !is_process_command_new(new_call) {
        return None;
    }
    methods.reverse();
    let (args_target_brain, has_stdin, terminal) =
        summarize_methods(&methods, const_aliases, local_brain_vars)?;
    let new_targets_brain = new_call
        .args
        .iter()
        .any(|arg| expr_is_brain_path(arg, const_aliases, local_brain_vars));
    Some(ChainInfo {
        new_call,
        targets_brain: new_targets_brain || args_target_brain,
        has_stdin,
        terminal,
    })
}

fn summarize_methods(
    methods: &[&ExprMethodCall],
    const_aliases: &BTreeSet<String>,
    local_brain_vars: &BTreeSet<String>,
) -> Option<(bool, bool, Option<Terminal>)> {
    let mut targets_brain = false;
    let mut has_stdin = false;
    let mut terminal = None;

    for call in methods {
        if terminal.is_some() {
            return None;
        }
        let name = call.method.to_string();
        match name.as_str() {
            "stdin" => has_stdin = true,
            "arg" | "args" => {
                if call
                    .args
                    .iter()
                    .any(|arg| arg_passes_brain_path(arg, const_aliases, local_brain_vars))
                {
                    targets_brain = true;
                }
            }
            "output" => terminal = Some(Terminal::Output),
            "spawn" => terminal = Some(Terminal::Spawn),
            "status" => terminal = Some(Terminal::Status),
            _ => {}
        }
    }
    Some((targets_brain, has_stdin, terminal))
}

pub(super) fn peel_result_wrappers(mut expr: &Expr) -> &Expr {
    loop {
        match expr {
            Expr::Paren(inner) => expr = &inner.expr,
            Expr::Group(inner) => expr = &inner.expr,
            Expr::Try(inner) => expr = &inner.expr,
            Expr::Reference(inner) => expr = &inner.expr,
            Expr::MethodCall(call)
                if matches!(
                    call.method.to_string().as_str(),
                    "unwrap"
                        | "expect"
                        | "unwrap_or_else"
                        | "ok"
                        | "is_ok"
                        | "is_ok_and"
                        | "map_err"
                ) =>
            {
                expr = &call.receiver;
            }
            _ => return expr,
        }
    }
}

fn is_process_command_new(call: &ExprCall) -> bool {
    let Expr::Path(expr_path) = &*call.func else {
        return false;
    };
    let segments: Vec<String> = expr_path
        .path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect();
    if segments.iter().any(|segment| segment == "clap") {
        return false;
    }
    matches!(
        segments.as_slice(),
        [.., command, new] if command == "Command" && new == "new"
    )
}

pub(super) fn single_pat_ident(pat: &Pat) -> Option<String> {
    match pat {
        Pat::Ident(ident) => Some(ident.ident.to_string()),
        Pat::Type(pat_type) => single_pat_ident(&pat_type.pat),
        _ => None,
    }
}

pub(super) fn is_var_path(expr: &Expr, var_name: &str) -> bool {
    match expr {
        Expr::Path(path) => path.path.is_ident(var_name),
        Expr::Paren(inner) => is_var_path(&inner.expr, var_name),
        Expr::Group(inner) => is_var_path(&inner.expr, var_name),
        _ => false,
    }
}

pub(super) fn expr_mentions_inherit(expr: &Expr) -> bool {
    struct InheritFinder(bool);
    impl<'ast> Visit<'ast> for InheritFinder {
        fn visit_path(&mut self, path: &'ast syn::Path) {
            if path
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "inherit")
            {
                self.0 = true;
            }
            syn::visit::visit_path(self, path);
        }
    }
    let mut finder = InheritFinder(false);
    finder.visit_expr(expr);
    finder.0
}

fn arg_passes_brain_path(
    expr: &Expr,
    const_aliases: &BTreeSet<String>,
    local_brain_vars: &BTreeSet<String>,
) -> bool {
    if expr_is_brain_path(expr, const_aliases, local_brain_vars) {
        return true;
    }
    match expr {
        Expr::Reference(inner) => {
            arg_passes_brain_path(&inner.expr, const_aliases, local_brain_vars)
        }
        Expr::Paren(inner) => arg_passes_brain_path(&inner.expr, const_aliases, local_brain_vars),
        Expr::Group(inner) => arg_passes_brain_path(&inner.expr, const_aliases, local_brain_vars),
        Expr::Array(array) => array
            .elems
            .iter()
            .any(|elem| expr_is_brain_path(elem, const_aliases, local_brain_vars)),
        Expr::Macro(expr_macro)
            if expr_macro
                .mac
                .path
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "vec") =>
        {
            Punctuated::<Expr, Token![,]>::parse_terminated
                .parse2(expr_macro.mac.tokens.clone())
                .is_ok_and(|elems| {
                    elems
                        .iter()
                        .any(|elem| expr_is_brain_path(elem, const_aliases, local_brain_vars))
                })
        }
        _ => false,
    }
}

pub(super) fn expr_is_brain_path(
    expr: &Expr,
    const_aliases: &BTreeSet<String>,
    local_brain_vars: &BTreeSet<String>,
) -> bool {
    match expr {
        Expr::Macro(expr_macro) => {
            expr_macro
                .mac
                .path
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "env")
                && syn::parse2::<syn::LitStr>(expr_macro.mac.tokens.clone())
                    .is_ok_and(|lit| lit.value() == BRAIN_BIN_ENV)
        }
        Expr::Path(expr_path) => expr_path.path.get_ident().is_some_and(|ident| {
            let name = ident.to_string();
            const_aliases.contains(&name) || local_brain_vars.contains(&name)
        }),
        Expr::Reference(inner) => expr_is_brain_path(&inner.expr, const_aliases, local_brain_vars),
        Expr::Paren(inner) => expr_is_brain_path(&inner.expr, const_aliases, local_brain_vars),
        Expr::Group(inner) => expr_is_brain_path(&inner.expr, const_aliases, local_brain_vars),
        Expr::MethodCall(call)
            if matches!(
                call.method.to_string().as_str(),
                "as_ref"
                    | "as_os_str"
                    | "to_str"
                    | "to_owned"
                    | "to_path_buf"
                    | "to_string"
                    | "clone"
                    | "unwrap"
                    | "expect"
            ) =>
        {
            expr_is_brain_path(&call.receiver, const_aliases, local_brain_vars)
        }
        Expr::Call(call) if call.args.len() == 1 => {
            let Expr::Path(func_path) = &*call.func else {
                return false;
            };
            let segments: Vec<String> = func_path
                .path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect();
            let is_path_ctor = matches!(
                segments.as_slice(),
                [.., ty, method]
                    if matches!(
                        (ty.as_str(), method.as_str()),
                        ("Path" | "OsStr", "new") | ("PathBuf" | "String" | "OsString", "from")
                    )
            );
            is_path_ctor
                && call
                    .args
                    .first()
                    .is_some_and(|arg| expr_is_brain_path(arg, const_aliases, local_brain_vars))
        }
        _ => false,
    }
}
