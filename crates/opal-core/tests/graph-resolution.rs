//! What the resolver produces for shapes that occur in real projects.

use crate::support;

use std::fs;
use std::path::Path;

use opal_core::graph::resolver::{ResolverHooks, ResolverOptions, resolve, resolve_with};
use opal_core::graph::{DependencyKind, DependencyTarget, ModuleSystem, SourceKind};
use support::{Project, entry, realistic_app};

fn graph_of(project: &Project, from: &str) -> opal_core::graph::Resolution {
    resolve(&project.root(), &entry(from), &ResolverOptions::default()).expect("resolve")
}

fn specifiers(resolution: &opal_core::graph::Resolution, module: &str) -> Vec<(String, String)> {
    let graph = &resolution.graph;
    let id = graph.id_of(&entry(module)).expect("module in graph");
    graph
        .module(id)
        .dependencies
        .iter()
        .map(|dependency| {
            let target = match &dependency.target {
                DependencyTarget::Module { id } => graph.module(*id).path.to_string(),
                DependencyTarget::Builtin { name } => format!("builtin:{name}"),
                DependencyTarget::Unresolved { .. } => "unresolved".to_string(),
            };
            (dependency.specifier.clone(), target)
        })
        .collect()
}

#[test]
fn test_resolves_relative_extensionless_and_index_specifiers() {
    let project = Project::new();
    project
        .write(
            "index.js",
            "import './sibling.js';\nimport './extensionless';\nimport './folder';\n",
        )
        .write("sibling.js", "")
        .write("extensionless.js", "")
        .write("folder/index.js", "");

    let resolution = graph_of(&project, "index.js");
    assert_eq!(
        specifiers(&resolution, "index.js"),
        vec![
            ("./sibling.js".to_string(), "sibling.js".to_string()),
            (
                "./extensionless".to_string(),
                "extensionless.js".to_string()
            ),
            ("./folder".to_string(), "folder/index.js".to_string()),
        ]
    );
}

#[test]
fn test_cycles_terminate_with_one_module_each() {
    let project = Project::new();
    project
        .write("a.js", "import './b.js';\nexport const a = 1;\n")
        .write("b.js", "import './a.js';\nexport const b = 1;\n");

    let resolution = graph_of(&project, "a.js");
    assert_eq!(resolution.graph.len(), 2);
    assert_eq!(resolution.graph.edge_count(), 2);
}

#[test]
fn test_require_and_dynamic_import_are_distinct_edges() {
    let project = Project::new();
    project
        .write(
            "index.js",
            "const a = require('./a.js');\nconst b = import('./b.js');\nexport { a, b };\n",
        )
        .write("a.js", "")
        .write("b.js", "");

    let resolution = graph_of(&project, "index.js");
    let id = resolution.graph.id_of(&entry("index.js")).unwrap();
    let kinds: Vec<DependencyKind> = resolution
        .graph
        .module(id)
        .dependencies
        .iter()
        .map(|dependency| dependency.kind)
        .collect();
    assert_eq!(
        kinds,
        vec![DependencyKind::Require, DependencyKind::DynamicImport]
    );
}

#[test]
fn test_type_only_imports_are_not_edges_by_default() {
    let project = Project::new();
    project
        .write(
            "index.ts",
            "import type { T } from './types';\nimport { value } from './value';\nexport const x: T = value;\n",
        )
        .write("types.ts", "export interface T { a: number }\n")
        .write("value.ts", "export const value = { a: 1 };\n");

    let resolution = graph_of(&project, "index.ts");
    assert_eq!(
        specifiers(&resolution, "index.ts"),
        vec![("./value".to_string(), "value.ts".to_string())]
    );

    let following = ResolverOptions {
        follow_type_only_imports: true,
        ..ResolverOptions::default()
    };
    let resolution = resolve(&project.root(), &entry("index.ts"), &following).unwrap();
    assert_eq!(resolution.graph.len(), 3);
}

#[test]
fn test_typescript_resolves_through_its_emitted_js_specifier() {
    let project = Project::new();
    project
        .write(
            "index.ts",
            "import { a } from './a.js';\nexport const b = a;\n",
        )
        .write("a.ts", "export const a = 1;\n");

    let resolution = graph_of(&project, "index.ts");
    assert_eq!(
        specifiers(&resolution, "index.ts"),
        vec![("./a.js".to_string(), "a.ts".to_string())]
    );
}

#[test]
fn test_exports_conditions_follow_the_edge_kind() {
    let project = Project::new();
    project
        .write(
            "index.js",
            "import esm from 'pkg';\nconst cjs = require('pkg');\nexport { esm, cjs };\n",
        )
        .write(
            "node_modules/pkg/package.json",
            r#"{ "exports": { "import": "./esm.mjs", "require": "./cjs.cjs" } }"#,
        )
        .write("node_modules/pkg/esm.mjs", "export default 1;\n")
        .write("node_modules/pkg/cjs.cjs", "module.exports = 1;\n");

    let resolution = graph_of(&project, "index.js");
    assert_eq!(
        specifiers(&resolution, "index.js"),
        vec![
            ("pkg".to_string(), "node_modules/pkg/esm.mjs".to_string()),
            ("pkg".to_string(), "node_modules/pkg/cjs.cjs".to_string()),
        ]
    );
}

#[test]
fn test_exports_never_resolve_outside_the_package() {
    // Found by the resolver fuzz target: a `*` capture carried `..` segments
    // straight through, and the target landed next to the package.
    let project = Project::new();
    project
        .write(
            "index.js",
            "import a from 'pkg/a';\n\
             import escaped from 'pkg/../../outside';\n\
             import direct from 'pkg/up';\n",
        )
        .write(
            "node_modules/pkg/package.json",
            r#"{ "exports": { "./up": "./lib/../../outside.js", "./*": "./lib/*.js" } }"#,
        )
        .write("node_modules/pkg/lib/a.js", "export default 1;\n")
        .write("node_modules/outside.js", "export default 2;\n");

    let resolution = graph_of(&project, "index.js");
    assert_eq!(
        specifiers(&resolution, "index.js"),
        vec![
            ("pkg/a".to_string(), "node_modules/pkg/lib/a.js".to_string()),
            ("pkg/../../outside".to_string(), "unresolved".to_string()),
            ("pkg/up".to_string(), "unresolved".to_string()),
        ]
    );
}

#[test]
fn test_module_system_follows_nearest_package_type() {
    let project = Project::new();
    project
        .write("package.json", r#"{ "type": "module" }"#)
        .write("index.js", "import './legacy/old.js';\n")
        .write("legacy/package.json", r#"{ "type": "commonjs" }"#)
        .write("legacy/old.js", "module.exports = 1;\n");

    let resolution = graph_of(&project, "index.js");
    let entry_id = resolution.graph.id_of(&entry("index.js")).unwrap();
    let legacy_id = resolution.graph.id_of(&entry("legacy/old.js")).unwrap();
    assert_eq!(resolution.graph.module(entry_id).system, ModuleSystem::Esm);
    assert_eq!(resolution.graph.module(legacy_id).system, ModuleSystem::Cjs);
}

#[test]
fn test_unresolved_specifiers_are_recorded_not_fatal() {
    let project = Project::new();
    project.write(
        "index.js",
        "import 'not-installed';\nimport './gone.js';\nimport 'node:fs';\n",
    );

    let resolution = graph_of(&project, "index.js");
    assert_eq!(resolution.graph.unresolved().count(), 2);
    assert_eq!(resolution.graph.diagnostics().len(), 2);

    let targets = specifiers(&resolution, "index.js");
    assert_eq!(
        targets[2],
        ("node:fs".to_string(), "builtin:fs".to_string())
    );
}

#[test]
fn test_malformed_package_json_does_not_stop_resolution() {
    let project = Project::new();
    project
        .write("index.js", "import 'pkg';\n")
        .write("node_modules/pkg/package.json", "{ this is not json")
        .write("node_modules/pkg/index.js", "module.exports = 1;\n");

    let resolution = graph_of(&project, "index.js");
    assert_eq!(
        specifiers(&resolution, "index.js"),
        vec![("pkg".to_string(), "node_modules/pkg/index.js".to_string())]
    );
    assert!(
        resolution
            .graph
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("invalid JSON"))
    );
}

#[test]
fn test_json_and_opaque_files_are_leaf_modules() {
    let project = Project::new();
    project
        .write(
            "index.js",
            "import data from './data.json';\nconst native = require('./addon.node');\nexport { data, native };\n",
        )
        .write("data.json", r#"{ "a": 1 }"#)
        .write("addon.node", "not really a binary");

    let resolution = graph_of(&project, "index.js");
    let json = resolution.graph.id_of(&entry("data.json")).unwrap();
    let node = resolution.graph.id_of(&entry("addon.node")).unwrap();
    assert_eq!(resolution.graph.module(json).source, SourceKind::Json);
    assert_eq!(resolution.graph.module(node).source, SourceKind::Opaque);
    assert!(resolution.graph.module(json).dependencies.is_empty());
}

#[test]
fn test_an_extensionless_shebang_script_is_walked() {
    // The shape of every npm bin script: no extension, a node shebang, and
    // real requires underneath it.
    let project = Project::new();
    project
        .write(
            "bin/cli",
            "#!/usr/bin/env node\nconst lib = require('../lib.js');\nlib.run();\n",
        )
        .write("lib.js", "module.exports.run = () => {};\n");

    let resolution = graph_of(&project, "bin/cli");
    let cli = resolution.graph.id_of(&entry("bin/cli")).expect("entry");

    assert_eq!(resolution.graph.module(cli).source, SourceKind::JavaScript);
    assert_eq!(
        specifiers(&resolution, "bin/cli"),
        vec![("../lib.js".to_string(), "lib.js".to_string())]
    );
}

#[test]
fn test_a_shebang_for_something_other_than_node_stays_opaque() {
    let project = Project::new();
    project
        .write("run.sh.bak", "#!/bin/sh\nrequire not javascript\n")
        .write(
            "bin/tool",
            "#!/usr/bin/env -S node --enable-source-maps\nrequire('./dep.js');\n",
        )
        .write("bin/dep.js", "module.exports = 1;\n")
        .write("notes", "just text, no shebang at all\n");

    for (path, expected) in [
        ("bin/tool", SourceKind::JavaScript),
        ("notes", SourceKind::Opaque),
    ] {
        let resolution = graph_of(&project, path);
        let id = resolution.graph.id_of(&entry(path)).expect("entry");
        assert_eq!(resolution.graph.module(id).source, expected, "{path}");
    }

    // `env -S node --flag` is still node, and its requires are still edges.
    let resolution = graph_of(&project, "bin/tool");
    assert_eq!(
        specifiers(&resolution, "bin/tool"),
        vec![("./dep.js".to_string(), "bin/dep.js".to_string())]
    );
}

#[test]
fn test_a_shebang_script_takes_its_module_system_from_the_nearest_manifest() {
    let project = Project::new();
    project
        .write("package.json", r#"{ "type": "module" }"#)
        .write("bin/cli", "#!/usr/bin/env node\nimport './lib.js';\n")
        .write("lib.js", "export const x = 1;\n");

    let resolution = graph_of(&project, "bin/cli");
    let cli = resolution.graph.id_of(&entry("bin/cli")).expect("entry");
    assert_eq!(resolution.graph.module(cli).system, ModuleSystem::Esm);
}

#[test]
fn test_trace_records_the_probes_a_result_depends_on() {
    let project = Project::new();
    project
        .write("index.js", "import './x';\n")
        .write("x/index.js", "");

    let resolution = graph_of(&project, "index.js");
    // `./x` was probed as a file, and as `./x.js`, before the directory index
    // won. Those absences are what a later run has to re-check.
    assert!(resolution.trace.missing.contains(&entry("x")));
    assert!(resolution.trace.missing.contains(&entry("x.js")));
    assert!(resolution.trace.files.contains_key(&entry("x/index.js")));
}

#[test]
fn test_realistic_project_matches_its_golden_snapshot() {
    let project = realistic_app();
    let resolution = graph_of(&project, "src/index.js");
    let json = resolution.graph.to_json();

    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/realistic-app.json");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        fs::create_dir_all(golden.parent().unwrap()).unwrap();
        fs::write(&golden, format!("{json}\n")).unwrap();
    }
    let expected = fs::read_to_string(&golden)
        .expect("golden missing; regenerate with UPDATE_GOLDEN=1 cargo test");
    assert_eq!(
        json.trim(),
        expected.trim(),
        "resolved graph changed shape; re-run with UPDATE_GOLDEN=1 if intended"
    );
}

#[test]
fn test_jsx_runtime_is_an_edge_only_when_asked_for_and_only_from_jsx() {
    let project = Project::new();
    project
        .write(
            "app.tsx",
            "import { Card } from './card.jsx';\nexport const App = () => <Card />;\n",
        )
        .write("card.jsx", "export const Card = () => <div />;\n")
        .write(
            "classic.jsx",
            "/** @jsxRuntime classic */\nexport const C = () => <div />;\n",
        )
        .write(
            "preact.jsx",
            "/** @jsxImportSource preact */\nexport const P = () => <div />;\n",
        )
        .write("plain.tsx", "export const none = 1;\n")
        // oxc reads pragmas only before the first statement, only after
        // whitespace or `*`, and lets the last of each kind win.
        .write(
            "late.jsx",
            "export const x = 1;\n/** @jsxImportSource preact */\nexport const L = () => <div />;\n",
        )
        .write(
            "quoted.jsx",
            "// this file does not use `@jsxRuntime classic`\nexport const Q = () => <div />;\n",
        )
        .write(
            "flipped.jsx",
            "/* @jsxRuntime classic @jsxRuntime automatic */\nexport const F = () => <div />;\n",
        )
        .write("node_modules/react/package.json", "{\"name\": \"react\"}\n")
        .write(
            "node_modules/react/jsx-runtime.js",
            "exports.jsx = () => {};\n",
        )
        .write(
            "node_modules/preact/package.json",
            "{\"name\": \"preact\"}\n",
        )
        .write(
            "node_modules/preact/jsx-runtime.js",
            "exports.jsx = () => {};\n",
        );

    // Off by default: the graph is the files' own imports.
    let resolution = graph_of(&project, "app.tsx");
    assert_eq!(
        specifiers(&resolution, "app.tsx"),
        vec![("./card.jsx".to_string(), "card.jsx".to_string())]
    );

    let options = ResolverOptions {
        jsx_runtime: Some("react".to_string()),
        ..ResolverOptions::default()
    };
    assert_ne!(options.digest(), ResolverOptions::default().digest());
    let edges = |file: &str| {
        let resolution = resolve(&project.root(), &entry(file), &options).unwrap();
        specifiers(&resolution, file)
    };
    assert_eq!(
        edges("app.tsx"),
        vec![
            ("./card.jsx".to_string(), "card.jsx".to_string()),
            (
                "react/jsx-runtime".to_string(),
                "node_modules/react/jsx-runtime.js".to_string()
            ),
        ]
    );
    assert_eq!(edges("classic.jsx"), vec![]);
    assert_eq!(
        edges("preact.jsx"),
        vec![(
            "preact/jsx-runtime".to_string(),
            "node_modules/preact/jsx-runtime.js".to_string()
        )]
    );
    assert_eq!(edges("plain.tsx"), vec![]);
    let react = vec![(
        "react/jsx-runtime".to_string(),
        "node_modules/react/jsx-runtime.js".to_string(),
    )];
    assert_eq!(edges("late.jsx"), react);
    assert_eq!(edges("quoted.jsx"), react);
    assert_eq!(edges("flipped.jsx"), react);
}

#[test]
fn test_node_exact_resolves_a_javascript_importer_as_node_does() {
    let project = Project::new();
    project
        .write(
            "main.mjs",
            "import './exact.mjs';\nimport './no-extension';\nimport './folder';\nimport 'pkg';\nimport 'pkg/sub';\n",
        )
        .write(
            "main.cjs",
            "require('./no-extension');\nrequire('./only-cjs');\nrequire('./folder');\nrequire('pkg/sub');\n",
        )
        .write("exact.mjs", "")
        .write("no-extension.js", "")
        .write("only-cjs.cjs", "")
        .write("folder/index.js", "")
        .write("node_modules/pkg/package.json", "{\"main\": \"./lib\"}\n")
        .write("node_modules/pkg/lib.js", "")
        .write("node_modules/pkg/sub.js", "")
        .write("ts.ts", "import './no-extension';\n");

    let options = ResolverOptions {
        node_exact: true,
        ..ResolverOptions::default()
    };
    let edges = |file: &str| {
        let resolution = resolve(&project.root(), &entry(file), &options).unwrap();
        specifiers(&resolution, file)
    };
    let resolved = |to: &str| to.to_string();
    // import: the file as named; a package main through legacyMainResolve.
    assert_eq!(
        edges("main.mjs"),
        vec![
            ("./exact.mjs".to_string(), resolved("exact.mjs")),
            ("./no-extension".to_string(), resolved("unresolved")),
            ("./folder".to_string(), resolved("unresolved")),
            ("pkg".to_string(), resolved("node_modules/pkg/lib.js")),
            ("pkg/sub".to_string(), resolved("unresolved")),
        ]
    );
    // require: .js, .json, .node, and directory indexes, but not .cjs.
    assert_eq!(
        edges("main.cjs"),
        vec![
            ("./no-extension".to_string(), resolved("no-extension.js")),
            ("./only-cjs".to_string(), resolved("unresolved")),
            ("./folder".to_string(), resolved("folder/index.js")),
            ("pkg/sub".to_string(), resolved("node_modules/pkg/sub.js")),
        ]
    );
    // A TypeScript importer is compiled, not run by Node: permissive.
    assert_eq!(
        edges("ts.ts"),
        vec![("./no-extension".to_string(), resolved("no-extension.js"))]
    );
}

#[test]
fn test_a_directory_specifier_and_a_package_subpath_resolve_as_written() {
    let project = Project::new();
    project
        .write("main.ts", "import './src/a.ts';\nimport 'pkg/sub';\n")
        .write("src/a.ts", "import '.';\nimport './';\n")
        .write("src.ts", "export const sibling = 1;\n")
        .write("src/index.ts", "export const index = 1;\n")
        .write("node_modules/pkg/index.js", "module.exports = 1;\n")
        .write("node_modules/pkg/sub.js", "module.exports = 2;\n");

    let resolution = graph_of(&project, "main.ts");
    // `.` and `./` name the directory, never a sibling file.
    assert_eq!(
        specifiers(&resolution, "src/a.ts"),
        vec![
            (".".to_string(), "src/index.ts".to_string()),
            ("./".to_string(), "src/index.ts".to_string()),
        ]
    );
    // A subpath of a package with no package.json is that file, not the
    // package's index.
    assert_eq!(
        specifiers(&resolution, "main.ts")[1],
        ("pkg/sub".to_string(), "node_modules/pkg/sub.js".to_string())
    );
}

#[test]
fn test_several_entries_share_one_graph() {
    let project = Project::new();
    project
        .write("a.test.js", "require('./shared');\n")
        .write("b.test.js", "import './shared.js';\nimport './only-b';\n")
        .write("shared.js", "")
        .write("only-b.js", "");

    let resolution = resolve_with(
        &project.root(),
        &[entry("a.test.js"), entry("b.test.js")],
        &ResolverOptions::default(),
        &ResolverHooks::default(),
    )
    .expect("resolve");
    let graph = &resolution.graph;
    assert_eq!(graph.len(), 4);
    assert_eq!(graph.module(graph.entry()).path.to_string(), "a.test.js");
    let shared = graph.id_of(&entry("shared.js")).expect("shared");
    let dependents: Vec<String> = graph
        .dependents(shared)
        .into_iter()
        .map(|id| graph.module(id).path.to_string())
        .collect();
    assert_eq!(dependents, vec!["a.test.js", "b.test.js"]);
}

#[test]
fn test_require_functions_count_as_require_edges() {
    let project = Project::new();
    project
        .write(
            "a.test.js",
            "jest.requireActual('./actual');\njest.mock('./mocked');\nother.requireActual('./ignored');\n",
        )
        .write("actual.js", "")
        .write("mocked.js", "")
        .write("ignored.js", "");

    let options = ResolverOptions {
        require_functions: vec!["jest.requireActual".to_string()],
        ..ResolverOptions::default()
    };
    let resolution = resolve(&project.root(), &entry("a.test.js"), &options).expect("resolve");
    assert_eq!(
        specifiers(&resolution, "a.test.js"),
        vec![("./actual".to_string(), "actual.js".to_string())]
    );
}

#[test]
fn test_packages_can_be_leaves() {
    let project = Project::new();
    project
        .write("index.js", "require('pkg');\n")
        .write("node_modules/pkg/package.json", r#"{"main": "main.js"}"#)
        .write("node_modules/pkg/main.js", "require('./inner');\n")
        .write("node_modules/pkg/inner.js", "");

    let options = ResolverOptions {
        packages_are_leaves: true,
        ..ResolverOptions::default()
    };
    let resolution = resolve(&project.root(), &entry("index.js"), &options).expect("resolve");
    assert_eq!(resolution.graph.len(), 2);
    assert!(specifiers(&resolution, "node_modules/pkg/main.js").is_empty());
}

#[test]
fn test_a_rewrite_hook_tries_its_candidates_in_order() {
    let project = Project::new();
    project
        .write(
            "index.js",
            "import '@/util';\nimport '@/missing';\nimport 'plain';\n",
        )
        .write("src/util.ts", "");

    let root = project.root();
    let source = root.join("src");
    let rewrite = |specifier: &str| {
        specifier.strip_prefix("@/").map(|rest| {
            vec![
                format!("{}/nope/{rest}", source.as_str()),
                format!("{}/{rest}", source.as_str()),
            ]
        })
    };
    let hooks = ResolverHooks {
        rewrite: Some(&rewrite),
    };
    let resolution = resolve_with(
        &root,
        &[entry("index.js")],
        &ResolverOptions::default(),
        &hooks,
    )
    .expect("resolve");
    assert_eq!(
        specifiers(&resolution, "index.js"),
        vec![
            ("@/util".to_string(), "src/util.ts".to_string()),
            ("@/missing".to_string(), "unresolved".to_string()),
            ("plain".to_string(), "unresolved".to_string()),
        ]
    );
}
