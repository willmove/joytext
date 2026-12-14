use super::{Language, PLAIN, Spans, Token};
use std::{ops::Range, sync::LazyLock};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};

macro_rules! grammars {
    ($($name:literal, $grammar:literal, [$($ext:literal),*], [$($file:literal),*], [$($alias:literal),*];)*) => {
        pub const GRAMMAR_LANGUAGES: &[Language] = &[
            $(Language {
                name: $name,
                grammar: Some($grammar),
                extensions: &[$($ext),*],
                filenames: &[$($file),*],
                aliases: &[$($alias),*],
                ..PLAIN
            },)*
        ];
    };
}

grammars! {
    "ActionScript", "ActionScript", ["as"], [], [];
    "Ada", "Ada", ["adb", "ads", "gpr"], [], [];
    "Apache Config", "Apache Conf", ["htaccess", "htpasswd"], [".htaccess", ".htpasswd"], ["apache"];
    "AppleScript", "AppleScript", ["applescript"], [], [];
    "ARM Assembly", "ARM Assembly", ["s"], [], ["arm", "asm-arm"];
    "AsciiDoc", "AsciiDoc (Asciidoctor)", ["adoc", "asciidoc"], [], [];
    "ASP", "ASP", ["asa", "asp"], [], [];
    "AWK", "AWK", ["awk"], [], [];
    "Batch", "Batch File", ["bat", "cmd"], [], ["batch", "cmd"];
    "BibTeX", "BibTeX", ["bib"], [], [];
    "C#", "C#", ["cs", "csx"], [], ["csharp"];
    "Cabal", "Cabal", ["cabal"], [], [];
    "Caddyfile", "Caddyfile", ["caddyfile"], ["Caddyfile"], ["caddy"];
    "CFML", "CFML", ["cfml", "cfm", "cfc"], [], ["coldfusion"];
    "Clojure", "Clojure", ["clj", "cljc", "cljs", "edn"], [], [];
    "CMake", "CMake", ["cmake"], ["CMakeLists.txt"], [];
    "COBOL", "COBOL", ["cbl", "cob", "cobol"], [], [];
    "CoffeeScript", "CoffeeScript", ["coffee", "cson"], ["Cakefile"], [];
    "Crontab", "Crontab", ["crontab"], ["crontab"], ["cron"];
    "Crystal", "Crystal", ["cr"], [], [];
    "CSS", "CSS", ["css"], [], [];
    "CSV", "Separated Values", ["csv"], [], [];
    "CUE", "CUE", ["cue"], [], [];
    "D", "D", ["d", "di"], [], [];
    "Dart", "Dart", ["dart"], [], [];
    "Diff", "Diff", ["diff", "patch"], [], [];
    "Dockerfile", "Dockerfile", ["dockerfile", "containerfile"], ["Dockerfile", "Containerfile", ".Dockerfile"], ["docker"];
    "Dotenv", "DotENV", ["env"], [".env", ".env.local", ".env.example", ".envrc", ".flaskenv"], ["dotenv"];
    "Elixir", "Elixir", ["ex", "exs"], [], [];
    "Elm", "Elm", ["elm"], [], [];
    "Email", "Email", ["eml"], [], [];
    "Erlang", "Erlang", ["erl", "hrl", "escript"], ["Emakefile"], [];
    "F#", "F#", ["fs", "fsi", "fsx"], [], ["fsharp"];
    "Fish", "Fish", ["fish"], [], [];
    "Fortran", "Fortran (Modern)", ["f90", "f95", "f03", "f08"], [], ["fortran"];
    "Fortran (fixed form)", "Fortran (Fixed Form)", ["f", "f77", "for"], [], ["fortran77"];
    "GDScript", "GDScript (Godot Engine)", ["gd"], [], ["godot"];
    "Git Attributes", "Git Attributes", ["gitattributes"], [".gitattributes"], [];
    "Git Commit", "Git Commit", [], ["COMMIT_EDITMSG", "MERGE_MSG", "TAG_EDITMSG"], ["gitcommit"];
    "Git Config", "Git Config", ["gitconfig"], [".gitconfig", ".gitmodules"], [];
    "Git Ignore", "Git Ignore", ["gitignore"], [".gitignore", ".dockerignore", ".npmignore"], [];
    "Git Rebase Todo", "Git Rebase Todo", [], ["git-rebase-todo"], ["gitrebase"];
    "GLSL", "GLSL", ["glsl", "vert", "frag", "geom", "comp", "vsh", "fsh", "gsh"], [], ["shader"];
    "Gnuplot", "gnuplot", ["gp", "gpl", "gnuplot", "plt"], [], [];
    "Go", "Go", ["go"], [], ["golang"];
    "Go Modules", "Gomod", [], ["go.mod", "go.work"], ["gomod"];
    "GraphQL", "GraphQL", ["graphql", "graphqls", "gql"], [], [];
    "Graphviz", "Graphviz (DOT)", ["dot", "gv"], [], [];
    "Groff / troff", "Groff/troff", ["groff", "troff", "man"], [], ["manpage", "roff"];
    "Groovy", "Groovy", ["groovy", "gvy", "gradle"], ["Jenkinsfile"], [];
    "Haskell", "Haskell", ["hs"], [], [];
    "Hosts", "Hosts File", [], ["hosts"], [];
    "HTML", "HTML", ["html", "htm", "shtml", "xhtml"], [], [];
    "HTML (EEx)", "HTML (EEx)", ["eex", "leex", "heex"], [], [];
    "HTML (Rails / ERB)", "HTML (Rails)", ["erb", "rhtml"], [], ["erb"];
    "HTML (Twig)", "HTML (Twig)", ["twig"], [], ["twig"];
    "HTTP", "HTTP Request and Response", ["http"], [], [];
    "Idris", "Idris", ["idr"], [], [];
    "INI", "INI", ["ini", "cfg", "desktop", "url"], [".editorconfig", ".pylintrc", ".coveragerc"], ["editorconfig"];
    "Java", "Java", ["java"], [], [];
    "Java Properties", "Java Properties", ["properties"], [], [];
    "JavaScript (JSX)", "JavaScript (Babel)", ["jsx"], [], [];
    "Jinja", "Jinja2", ["jinja", "jinja2", "j2"], [], ["jinja2"];
    "JQ", "JQ", ["jq"], [], [];
    "Jsonnet", "jsonnet", ["jsonnet", "libsonnet"], [], [];
    "JSP", "Java Server Page (JSP)", ["jsp"], [], [];
    "Julia", "Julia", ["jl"], [], [];
    "Kotlin", "Kotlin", ["kt", "kts"], [], [];
    "LaTeX", "LaTeX", ["tex", "ltx"], [], ["latex"];
    "Lean 4", "Lean 4", ["lean"], [], ["lean"];
    "Less", "Less", ["less"], [], [];
    "Lisp", "Lisp", ["lisp", "cl", "el", "scm", "ss"], [], ["elisp", "scheme", "common-lisp"];
    "Literate Haskell", "Literate Haskell", ["lhs"], [], [];
    "LLVM IR", "LLVM", ["ll"], [], ["llvm"];
    "Log", "log", ["log"], [], [];
    "Lua", "Lua", ["lua"], [], [];
    "Makefile", "Makefile", ["mk", "mak"], ["Makefile", "GNUmakefile", "Makefile.am", "Makefile.in"], ["make"];
    "MATLAB", "MATLAB", ["matlab"], [], ["octave"];
    "MediaWiki", "MediaWiki", ["mediawiki", "wiki"], [], [];
    "Nginx", "nginx", [], ["nginx.conf", "mime.types", "fastcgi_params"], ["nginx"];
    "Nim", "Nim", ["nim", "nims", "nimble"], [], [];
    "Ninja", "Ninja", ["ninja"], ["build.ninja"], [];
    "Nix", "Nix", ["nix"], [], [];
    "NSIS", "NSIS", ["nsi", "nsh"], [], [];
    "Objective-C", "Objective-C", ["m"], [], ["objc"];
    "Objective-C++", "Objective-C++", ["mm"], [], ["objcpp"];
    "OCaml", "OCaml", ["ml", "mli"], [], [];
    "Odin", "Odin", ["odin"], [], [];
    "Org Mode", "orgmode", ["org"], [], ["org"];
    "Pascal", "Pascal", ["pas", "dpr"], [], ["delphi"];
    "Perl", "Perl", ["pl", "pm", "pod"], [], ["perl5"];
    "PHP", "PHP", ["php", "php3", "php4", "php5", "phpt", "phtml"], [], [];
    "PowerShell", "PowerShell", ["ps1", "psm1", "psd1"], [], ["pwsh"];
    "Protocol Buffers", "Protocol Buffer", ["proto", "protobuf"], [], ["protobuf"];
    "Protocol Buffers (Text)", "Protocol Buffer (TEXT)", ["pbtxt", "textproto", "prototxt"], [], ["textpb"];
    "Puppet", "Puppet", ["pp", "epp"], [], [];
    "PureScript", "PureScript", ["purs"], [], [];
    "QML", "QML", ["qml", "qmlproject"], [], [];
    "R", "R", ["r"], [".Rprofile"], ["rscript"];
    "Racket", "Racket", ["rkt"], [], [];
    "Rego", "Rego", ["rego"], [], ["opa"];
    "Requirements", "Requirements.txt", [], ["requirements.txt", "requirements.in"], ["pip"];
    "reStructuredText", "reStructuredText", ["rst", "rest"], [], [];
    "Robot Framework", "Robot Framework", ["robot", "resource"], [], ["robot"];
    "Ruby", "Ruby", ["rb", "gemspec", "rake"], ["Gemfile", "Rakefile", "Brewfile", "Podfile", "Vagrantfile", "Fastfile"], [];
    "Ruby Haml", "Ruby Haml", ["haml"], [], ["haml"];
    "Ruby Slim", "Ruby Slim", ["slim"], [], ["slim"];
    "Salt State", "Salt State (SLS)", ["sls"], [], ["salt"];
    "Sass", "Sass", ["sass"], [], [];
    "Scala", "Scala", ["scala", "sbt", "sc"], [], [];
    "SCSS", "SCSS", ["scss"], [], [];
    "SML", "SML", ["sml"], [], ["standard-ml"];
    "Solidity", "Solidity", ["sol"], [], [];
    "SQL", "SQL", ["sql", "ddl", "dml"], [], ["postgresql", "sqlite", "mysql"];
    "SSH Config", "SSH Config", [], ["ssh_config", "sshd_config"], ["ssh"];
    "Stylus", "Stylus", ["styl", "stylus"], [], [];
    "Svelte", "Svelte", ["svelte"], [], [];
    "Swift", "Swift", ["swift"], [], [];
    "SystemVerilog", "SystemVerilog", ["sv", "svh"], [], [];
    "Tcl", "Tcl", ["tcl"], [], [];
    "Terraform / HCL", "Terraform", ["tf", "tfvars", "hcl"], [], ["terraform"];
    "Textile", "Textile", ["textile"], [], [];
    "Todo.txt", "Todo.txt", [], ["todo.txt", "done.txt"], ["todo"];
    "TSV", "Tab Separated Values", ["tsv"], [], [];
    "TypeScript (TSX)", "TypeScriptReact", ["tsx"], [], [];
    "Typst", "Typst", ["typ"], [], [];
    "Verilog", "Verilog", ["v"], [], [];
    "VHDL", "VHDL", ["vhd", "vhdl"], [], [];
    "Vim Script", "VimL", ["vim"], [".vimrc", "vimrc", ".gvimrc", "gvimrc"], ["viml", "vimscript"];
    "Vue", "Vue Component", ["vue"], [], [];
    "Vyper", "Vyper", ["vy"], [], [];
    "WGSL", "WGSL", ["wgsl"], [], ["webgpu"];
    "x86_64 Assembly", "x86_64 Assembly", ["asm", "nasm", "yasm"], [], ["x86", "assembly"];
    "XML", "XML", ["xml", "xsl", "xslt", "xsd", "svg", "plist", "xaml", "rss"], [], [];
    "Zig", "Zig", ["zig", "zon"], [], [];
}

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

#[derive(Clone)]
pub(super) struct GrammarState {
    parser: ParseState,
    scopes: ScopeStack,
}

pub(super) fn highlight(
    text: &str,
    grammar: &str,
    state: &mut Option<Box<GrammarState>>,
    mut spans: Option<&mut Spans>,
) {
    if state.is_none() {
        let Some(syntax) = SYNTAXES.find_syntax_by_name(grammar) else {
            return;
        };
        *state = Some(Box::new(GrammarState {
            parser: ParseState::new(syntax),
            scopes: ScopeStack::new(),
        }));
    }
    let mut input = String::with_capacity(text.len() + 1);
    input.push_str(text);
    input.push('\n');
    let current = state.as_mut().unwrap();
    let Ok(ops) = current.parser.parse_line(&input, &SYNTAXES) else {
        *state = None;
        return;
    };
    let mut start = 0;
    for (end, operation) in ops {
        let end = end.min(text.len());
        if let Some(spans) = &mut spans {
            paint(spans, start..end, &current.scopes);
        }
        if current.scopes.apply(&operation).is_err() {
            *state = None;
            return;
        }
        start = end;
    }
    if let Some(spans) = spans {
        paint(spans, start..text.len(), &current.scopes);
    }
}

fn paint(spans: &mut Spans, range: Range<usize>, scopes: &ScopeStack) {
    if range.is_empty() {
        return;
    }
    let Some(token) = scopes
        .as_slice()
        .iter()
        .rev()
        .find_map(|&scope| scope_token(scope))
    else {
        return;
    };
    if let Some((previous, kind)) = spans.last_mut()
        && *kind == token
        && previous.end == range.start
    {
        previous.end = range.end;
    } else {
        spans.push((range, token));
    }
}

fn scope_token(scope: Scope) -> Option<Token> {
    static SELECTORS: LazyLock<Vec<(Scope, Token)>> = LazyLock::new(|| {
        [
            ("comment", Token::Comment),
            ("punctuation.definition.comment", Token::Comment),
            ("string", Token::String),
            ("constant.numeric", Token::Number),
            ("keyword", Token::Keyword),
            ("storage", Token::Keyword),
            ("constant.language", Token::Keyword),
            ("entity.name.tag", Token::Keyword),
            ("entity.name.function", Token::Link),
            ("entity.name.type", Token::Link),
            ("support.type", Token::Link),
            ("support.function", Token::Link),
            ("entity.other.attribute-name", Token::Link),
            ("markup.heading", Token::Heading),
            ("markup.inserted", Token::String),
            ("markup.deleted", Token::Keyword),
            ("markup.bold", Token::Emphasis),
            ("markup.italic", Token::Emphasis),
            ("markup.underline.link", Token::Link),
            ("markup.raw", Token::Code),
        ]
        .into_iter()
        .map(|(selector, token)| (Scope::new(selector).unwrap(), token))
        .collect()
    });
    SELECTORS
        .iter()
        .find_map(|&(selector, token)| selector.is_prefix_of(scope).then_some(token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_grammar_is_available_and_can_parse() {
        for language in GRAMMAR_LANGUAGES {
            let syntax = SYNTAXES
                .find_syntax_by_name(language.grammar.unwrap())
                .unwrap_or_else(|| panic!("Missing grammar for {}", language.name));
            let mut parser = ParseState::new(syntax);
            assert!(
                parser.parse_line("test 123\n", &SYNTAXES).is_ok(),
                "{}",
                language.name
            );
        }
    }
}
