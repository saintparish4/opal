//! A registry made of files, for tests.
//!
//! Feature-gated (`fixtures`) so none of it compiles into a release binary. It
//! exists because the install pipeline's most important properties — crash
//! convergence, concurrency, layout — cannot be tested against the public
//! registry: the network makes them slow and flaky, and a chaos test that
//! downloads express fifty times is a test nobody runs. Pointing
//! `$OPAL_REGISTRY` at one of these exercises the real client, the real
//! integrity check, and the real tarball reader.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::integrity::{Algorithm, Integrity};

/// One package version to publish.
#[derive(Clone, Debug)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub dependencies: BTreeMap<String, String>,
    pub dev_dependencies: BTreeMap<String, String>,
    pub optional_dependencies: BTreeMap<String, String>,
    pub peer_dependencies: BTreeMap<String, String>,
    pub optional_peers: Vec<String>,
    pub bin: BTreeMap<String, String>,
    pub scripts: BTreeMap<String, String>,
    pub os: Vec<String>,
    pub cpu: Vec<String>,
    pub libc: Vec<String>,
    /// Registry state rather than package contents: it goes in the
    /// packument's version entry, never the tarball's `package.json`.
    pub deprecated: Option<String>,
    /// Extra files beyond the generated `package.json`, as (path, contents,
    /// executable).
    pub files: Vec<(String, Vec<u8>, bool)>,
    /// The tarball's file name, when it is not npm's `<name>-<version>.tgz`.
    pub tarball_file: Option<String>,
}

impl Package {
    pub fn new(name: &str, version: &str) -> Self {
        Self {
            name: name.to_string(),
            version: version.to_string(),
            dependencies: BTreeMap::new(),
            dev_dependencies: BTreeMap::new(),
            optional_dependencies: BTreeMap::new(),
            peer_dependencies: BTreeMap::new(),
            optional_peers: Vec::new(),
            bin: BTreeMap::new(),
            scripts: BTreeMap::new(),
            os: Vec::new(),
            cpu: Vec::new(),
            libc: Vec::new(),
            deprecated: None,
            files: Vec::new(),
            tarball_file: None,
        }
    }

    pub fn dependency(mut self, name: &str, spec: &str) -> Self {
        self.dependencies.insert(name.to_string(), spec.to_string());
        self
    }

    /// A package's own dev tooling, which no install ever fetches. Published
    /// so the classifier can be tested against the shape that misleads it.
    pub fn dev_dependency(mut self, name: &str, spec: &str) -> Self {
        self.dev_dependencies
            .insert(name.to_string(), spec.to_string());
        self
    }

    /// `"string-width-cjs": "npm:string-width@^4.2.0"` — install that package
    /// under this name.
    pub fn alias(mut self, name: &str, target: &str, range: &str) -> Self {
        self.dependencies
            .insert(name.to_string(), format!("npm:{target}@{range}"));
        self
    }

    pub fn optional_dependency(mut self, name: &str, spec: &str) -> Self {
        self.optional_dependencies
            .insert(name.to_string(), spec.to_string());
        self
    }

    pub fn optional_peer(mut self, name: &str, spec: &str) -> Self {
        self.peer_dependencies
            .insert(name.to_string(), spec.to_string());
        self.optional_peers.push(name.to_string());
        self
    }

    /// Publishes with npm's `os`/`cpu` constraints, negations included.
    pub fn platform(mut self, os: &[&str], cpu: &[&str]) -> Self {
        self.os = os.iter().map(|item| (*item).to_string()).collect();
        self.cpu = cpu.iter().map(|item| (*item).to_string()).collect();
        self
    }

    /// Publishes with npm's `libc` constraint. As on the public registry, the
    /// packument leaves it out, and the version's own document has it.
    pub fn libc(mut self, libc: &[&str]) -> Self {
        self.libc = libc.iter().map(|item| (*item).to_string()).collect();
        self
    }

    pub fn deprecated(mut self, message: &str) -> Self {
        self.deprecated = Some(message.to_string());
        self
    }

    pub fn file(mut self, path: &str, contents: &str) -> Self {
        self.files
            .push((path.to_string(), contents.as_bytes().to_vec(), false));
        self
    }

    pub fn executable(mut self, path: &str, contents: &str) -> Self {
        self.files
            .push((path.to_string(), contents.as_bytes().to_vec(), true));
        self
    }

    pub fn bin(mut self, command: &str, path: &str) -> Self {
        self.bin.insert(command.to_string(), path.to_string());
        self
    }

    /// Publishes the tarball under another file name, as the registry keeps a
    /// few old versions: express 3.0.0-rc3 is `express-3.0.0rc3.tgz`.
    pub fn tarball_file(mut self, file_name: &str) -> Self {
        self.tarball_file = Some(file_name.to_string());
        self
    }

    pub fn script(mut self, event: &str, command: &str) -> Self {
        self.scripts.insert(event.to_string(), command.to_string());
        self
    }

    fn manifest_json(&self) -> serde_json::Value {
        let mut value = serde_json::json!({
            "name": self.name,
            "version": self.version,
            "main": "index.js",
        });
        let object = value.as_object_mut().expect("object");
        if !self.dependencies.is_empty() {
            object.insert("dependencies".into(), serde_json::json!(self.dependencies));
        }
        if !self.dev_dependencies.is_empty() {
            object.insert(
                "devDependencies".into(),
                serde_json::json!(self.dev_dependencies),
            );
        }
        if !self.optional_dependencies.is_empty() {
            object.insert(
                "optionalDependencies".into(),
                serde_json::json!(self.optional_dependencies),
            );
        }
        if !self.peer_dependencies.is_empty() {
            object.insert(
                "peerDependencies".into(),
                serde_json::json!(self.peer_dependencies),
            );
            let meta: BTreeMap<&String, serde_json::Value> = self
                .optional_peers
                .iter()
                .map(|name| (name, serde_json::json!({ "optional": true })))
                .collect();
            object.insert("peerDependenciesMeta".into(), serde_json::json!(meta));
        }
        if !self.bin.is_empty() {
            object.insert("bin".into(), serde_json::json!(self.bin));
        }
        if !self.scripts.is_empty() {
            object.insert("scripts".into(), serde_json::json!(self.scripts));
        }
        if !self.os.is_empty() {
            object.insert("os".into(), serde_json::json!(self.os));
        }
        if !self.cpu.is_empty() {
            object.insert("cpu".into(), serde_json::json!(self.cpu));
        }
        value
    }

    /// The tarball as npm would ship it, `package/` prefix and all.
    fn tarball(&self) -> Vec<u8> {
        let mut files: Vec<(String, Vec<u8>, bool)> = vec![(
            "package.json".to_string(),
            serde_json::to_vec_pretty(&self.manifest_json()).expect("serializable"),
            false,
        )];
        if !self.files.iter().any(|(path, _, _)| path == "index.js") {
            files.push((
                "index.js".to_string(),
                format!("module.exports = {:?};\n", self.name).into_bytes(),
                false,
            ));
        }
        files.extend(self.files.iter().cloned());
        files.sort();

        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        {
            let mut builder = tar::Builder::new(&mut encoder);
            for (path, contents, executable) in files {
                let mut header = tar::Header::new_gnu();
                header.set_size(contents.len() as u64);
                header.set_mode(if executable { 0o755 } else { 0o644 });
                header.set_mtime(0);
                header.set_cksum();
                builder
                    .append_data(&mut header, format!("package/{path}"), contents.as_slice())
                    .expect("append");
            }
            builder.finish().expect("finish");
        }
        encoder.finish().expect("gzip")
    }
}

pub struct FixtureRegistry {
    directory: PathBuf,
    published: BTreeMap<String, Vec<(Package, Integrity, PathBuf)>>,
}

impl FixtureRegistry {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        let directory = directory.into();
        std::fs::create_dir_all(&directory).expect("create fixture registry");
        Self {
            directory,
            published: BTreeMap::new(),
        }
    }

    /// The value to put in `$OPAL_REGISTRY`.
    pub fn url(&self) -> String {
        format!("file://{}", self.directory.display())
    }

    pub fn publish(&mut self, mut package: Package) -> &mut Self {
        let tarball = package.tarball();
        let integrity = Integrity::of(Algorithm::Sha512, &tarball);
        // Where npm keeps it, `<name>/-/<unscoped>-<version>.tgz`, so a fixture
        // install takes the same path through `verify_tarball_url` as a real one.
        let unscoped = package.name.rsplit('/').next().unwrap_or(&package.name);
        let file_name = package
            .tarball_file
            .clone()
            .unwrap_or_else(|| format!("{unscoped}-{}.tgz", package.version));
        let directory = self.directory.join(&package.name).join("-");
        std::fs::create_dir_all(&directory).expect("create tarball directory");
        let path = directory.join(file_name);
        std::fs::write(&path, &tarball).expect("write tarball");
        if !package.libc.is_empty() {
            let mut document = package.manifest_json();
            document["libc"] = serde_json::json!(package.libc);
            std::fs::write(
                self.directory
                    .join(&package.name)
                    .join(format!("{}.json", package.version)),
                document.to_string(),
            )
            .expect("write version document");
        }

        // The packument needs only the manifest from here on. Keeping the
        // files would hold every published byte in memory, which a benchmark
        // registry of real-sized packages cannot afford.
        package.files = Vec::new();
        let name = package.name.clone();
        self.published
            .entry(name.clone())
            .or_default()
            .push((package, integrity, path));
        self.write_packument(&name);
        self
    }

    fn write_packument(&self, name: &str) {
        let entries = self.published.get(name).expect("published");
        let mut versions = serde_json::Map::new();
        let mut latest = String::new();

        for (package, integrity, path) in entries {
            let mut value = package.manifest_json();
            let entry = value.as_object_mut().expect("object");
            entry.insert(
                "dist".into(),
                serde_json::json!({
                    "tarball": format!("file://{}", path.display()),
                    "integrity": integrity.to_string(),
                }),
            );
            if let Some(message) = &package.deprecated {
                entry.insert("deprecated".into(), serde_json::json!(message));
            }
            versions.insert(package.version.clone(), value);
            // Fixtures publish in ascending order, so the last one is latest.
            latest = package.version.clone();
        }

        let packument = serde_json::json!({
            "name": name,
            "dist-tags": { "latest": latest },
            "versions": versions,
        });
        let path = self.directory.join(format!("{name}.json"));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create scope directory");
        }
        std::fs::write(
            path,
            serde_json::to_vec_pretty(&packument).expect("serializable"),
        )
        .expect("write packument");
    }
}

/// Writes a project `package.json`.
pub fn write_project(root: &Path, manifest: serde_json::Value) {
    std::fs::create_dir_all(root).expect("create project");
    std::fs::write(
        root.join("package.json"),
        serde_json::to_vec_pretty(&manifest).expect("serializable"),
    )
    .expect("write package.json");
}
