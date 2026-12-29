//! `Pome.toml` (spec 4.7).
//!
//! `[build]` is not read here: emela-driver reads `[build].target` on its own (spec
//! `[module.pome]`, E2302), since only the build of the project itself uses it.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde::de::value::MapAccessDeserializer;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::license::is_license_expression;
use crate::source_path::SourcePath;
use crate::version::Version;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: SourcePath,
    /// `[pome].version`, held as the tag (`v` + the written version).
    pub version: Version,
    /// The minimum compiler version the Pome needs, as written (`0.20.1`). Not compared here:
    /// emela-driver compares it with the compiler's version when it reads the dependencies (spec
    /// `[module.pome]`, E2304 and W2301).
    pub emela: String,
    /// `[pome].module`: the root name the author chose.
    pub module: Option<String>,
    /// `[pome].targets`: the targets the Pome runs on; `None` for all of them.
    pub targets: Option<Vec<String>>,
    /// `[pome].license`: the SPDX license expression the author declares (spec `[pome.manifest]`).
    /// `None` when it is omitted, and also when it is not a string or not an SPDX license
    /// expression: such a Pome declares no license. The warning for the Pome being built is
    /// emela-driver's, which needs the position of the value.
    pub license: Option<String>,
    pub dependencies: BTreeMap<SourcePath, Requirement>,
    /// `[dev-dependencies]`: used only by the tests under `test/`; ignored when depended on.
    pub dev_dependencies: BTreeMap<SourcePath, Requirement>,
    pub replace: BTreeMap<SourcePath, PathBuf>,
    /// `[external].allow`: the Pomes whose `@external` the Pome allows when it is built.
    pub external: Vec<SourcePath>,
    /// `[experimental]`: the experimental features the Pome enables or disables, by name (spec
    /// `[module.pome]`, `[intro.experimental]`). Only boolean values are kept: a value that is not
    /// a boolean has no effect (`[pome.manifest]`), and an `[experimental]` that is not a table
    /// does not fail the parse. The names are not checked here; emela-driver knows the features
    /// and reports W2304 and W2305 for the Pome being built, at the key or the value.
    pub experimental: BTreeMap<String, bool>,
}

/// The targets `[pome].targets` may name (spec chapter 16).
pub const TARGETS: [&str; 3] = ["js", "wasm", "native"];

/// An entry of `[dependencies]` or `[dev-dependencies]`: "this version or above".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    pub version: Version,
    /// The root name the depending side gives the dependency.
    pub module: Option<String>,
}

/// `"v0.2.0"`, or `{ version = "v1.4.0", module = "AcmeHttp" }`. The form is chosen by the type of
/// the value, so a mistake inside it is reported as what it is.
impl<'de> Deserialize<'de> for Requirement {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Table {
            version: Version,
            module: Option<String>,
        }

        struct Entry;

        impl<'de> Visitor<'de> for Entry {
            type Value = Requirement;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a version such as `v1.2.3`, or a table with `version`")
            }

            fn visit_str<E: de::Error>(self, version: &str) -> Result<Requirement, E> {
                Ok(Requirement {
                    version: Version::parse(version).map_err(E::custom)?,
                    module: None,
                })
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Requirement, A::Error> {
                let Table { version, module } =
                    Table::deserialize(MapAccessDeserializer::new(map))?;
                Ok(Requirement { version, module })
            }
        }

        deserializer.deserialize_any(Entry)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    /// The same Pome is in both `[dependencies]` and `[dev-dependencies]` (E2308).
    InBoth(SourcePath),
    Invalid(String),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestError::InBoth(path) => {
                write!(
                    f,
                    "`{path}` is in both [dependencies] and [dev-dependencies]"
                )
            }
            ManifestError::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ManifestError {}

// The file as written. `[build]` is read by the driver (`[build].target`), so it is not here.
#[derive(Deserialize)]
struct File {
    pome: PomeSection,
    #[serde(default)]
    dependencies: BTreeMap<SourcePath, Requirement>,
    #[serde(default, rename = "dev-dependencies")]
    dev_dependencies: BTreeMap<SourcePath, Requirement>,
    #[serde(default)]
    replace: BTreeMap<SourcePath, ReplaceEntry>,
    #[serde(default)]
    external: ExternalSection,
    /// Any value, so that a malformed `[experimental]` does not fail the parse.
    experimental: Option<toml::Value>,
}

#[derive(Deserialize, Default)]
struct ExternalSection {
    #[serde(default)]
    allow: Vec<SourcePath>,
}

#[derive(Deserialize)]
struct PomeSection {
    name: SourcePath,
    version: String,
    emela: String,
    module: Option<String>,
    targets: Option<Vec<String>>,
    /// Any value, so that a `license` that is not a string does not fail the parse.
    license: Option<toml::Value>,
}

#[derive(Deserialize)]
struct ReplaceEntry {
    path: PathBuf,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
        let file: File = toml::from_str(text).map_err(|e| ManifestError::Invalid(e.to_string()))?;
        let version = Version::parse(&format!("v{}", file.pome.version)).map_err(|_| {
            ManifestError::Invalid(format!(
                "`[pome].version` `{}` is not a semver such as `0.3.2`",
                file.pome.version
            ))
        })?;
        if !file.pome.name.is_version_of(&version) {
            return Err(ManifestError::Invalid(format!(
                "`[pome].version` {} does not match the major of `{}` (v2 and above end in `/vN`)",
                file.pome.version, file.pome.name
            )));
        }
        let (dependencies, dev_dependencies) = (file.dependencies, file.dev_dependencies);
        for (path, requirement) in dependencies.iter().chain(&dev_dependencies) {
            if !path.is_version_of(&requirement.version) {
                return Err(ManifestError::Invalid(format!(
                    "`{path}` = \"{}\": the major does not match the path (v2 and above end in `/vN`)",
                    requirement.version
                )));
            }
        }
        if let Some(both) = dev_dependencies
            .keys()
            .find(|p| dependencies.contains_key(*p))
        {
            return Err(ManifestError::InBoth(both.clone()));
        }
        if let Some(unknown) = file
            .pome
            .targets
            .iter()
            .flatten()
            .find(|t| !TARGETS.contains(&t.as_str()))
        {
            return Err(ManifestError::Invalid(format!(
                "`[pome].targets`: unknown target `{unknown}` (expected one of {})",
                TARGETS.join(", ")
            )));
        }
        Ok(Manifest {
            name: file.pome.name,
            version,
            emela: file.pome.emela,
            module: file.pome.module,
            targets: file.pome.targets,
            license: file
                .pome
                .license
                .and_then(|v| v.as_str().map(str::to_string))
                .filter(|l| is_license_expression(l)),
            dependencies,
            dev_dependencies,
            replace: file.replace.into_iter().map(|(k, v)| (k, v.path)).collect(),
            external: file.external.allow,
            experimental: file
                .experimental
                .as_ref()
                .and_then(toml::Value::as_table)
                .into_iter()
                .flatten()
                .filter_map(|(name, value)| Some((name.clone(), value.as_bool()?)))
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_example_of_the_spec() {
        let m = Manifest::parse(
            r#"
[pome]
name = "github.com/emela-lang/quince"
version = "0.3.2"
emela = "0.20.1"
module = "Quince"
license = "MIT OR Apache-2.0"

[dependencies]
"github.com/emela-lang/x" = "v0.2.0"
"github.com/acme/http"    = { version = "v1.4.0", module = "AcmeHttp" }

[replace]
"github.com/emela-lang/x" = { path = "../x" }

[build]
target = "native"
"#,
        )
        .unwrap();
        assert_eq!(m.name.as_str(), "github.com/emela-lang/quince");
        assert_eq!(m.version.as_str(), "v0.3.2");
        assert_eq!(m.module.as_deref(), Some("Quince"));
        assert_eq!(m.license.as_deref(), Some("MIT OR Apache-2.0"));
        let http = &m.dependencies[&SourcePath::parse("github.com/acme/http").unwrap()];
        assert_eq!(
            (http.version.as_str(), http.module.as_deref()),
            ("v1.4.0", Some("AcmeHttp"))
        );
        assert_eq!(
            m.replace[&SourcePath::parse("github.com/emela-lang/x").unwrap()],
            PathBuf::from("../x")
        );
    }

    #[test]
    fn rejects_a_major_that_does_not_match_the_path() {
        let base =
            "[pome]\nname = \"github.com/acme/x\"\nversion = \"0.1.0\"\nemela = \"0.20.1\"\n";
        assert!(
            Manifest::parse(&format!(
                "{base}[dependencies]\n\"github.com/acme/http\" = \"v2.0.0\"\n"
            ))
            .is_err()
        );
        assert!(
            Manifest::parse(&format!(
                "{base}[dependencies]\n\"github.com/acme/http/v2\" = \"v2.0.0\"\n"
            ))
            .is_ok()
        );
        assert!(Manifest::parse(&base.replace("0.1.0", "2.0.0")).is_err());
    }

    #[test]
    fn requires_name_version_and_emela() {
        assert!(
            Manifest::parse("[pome]\nname = \"github.com/acme/x\"\nversion = \"0.1.0\"\n").is_err()
        );
        assert!(
            Manifest::parse(
                "[pome]\nname = \"github.com/acme/x\"\nversion = \"v0.1.0\"\nemela = \"0.20.1\"\n"
            )
            .is_err()
        );
    }

    #[test]
    fn reads_external_and_targets() {
        let base =
            "[pome]\nname = \"github.com/acme/x\"\nversion = \"0.1.0\"\nemela = \"0.21.0\"\n";
        let m = Manifest::parse(&format!("{base}targets = [\"js\"]\n\n[external]\nallow = [\"github.com/emela-lang/x/platform-cloudflare\"]\n")).unwrap();
        assert_eq!(m.targets, Some(vec!["js".to_string()]));
        assert_eq!(
            m.external,
            [SourcePath::parse("github.com/emela-lang/x/platform-cloudflare").unwrap()]
        );
        let m = Manifest::parse(base).unwrap();
        assert_eq!((m.targets, m.external.len()), (None, 0));
        assert!(Manifest::parse(&format!("{base}targets = [\"node\"]\n")).is_err());
        let error = Manifest::parse(&format!("{base}targets = [\"c-embedded\"]\n"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown target `c-embedded`"), "{error}");
        assert!(
            error.contains("(expected one of js, wasm, native)"),
            "{error}"
        );
        // `[target.native]`: `c`, the name of `native` before 0.28, is an unknown target since 0.29.
        let error = Manifest::parse(&format!("{base}targets = [\"native\", \"c\"]\n"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown target `c`"), "{error}");
    }

    /// `[pome.manifest]`: a `license` that is not a string or not an SPDX license expression does
    /// not fail the parse; the Pome is treated as declaring no license.
    #[test]
    fn reads_license() {
        let base =
            "[pome]\nname = \"github.com/acme/x\"\nversion = \"0.1.0\"\nemela = \"0.27.0\"\n";
        let license = |line: &str| Manifest::parse(&format!("{base}{line}\n")).unwrap().license;
        assert_eq!(license(""), None);
        assert_eq!(
            license("license = \"MIT OR Apache-2.0\""),
            Some("MIT OR Apache-2.0".to_string())
        );
        assert_eq!(license("license = \"MIT/Apache\""), None);
        assert_eq!(license("license = 1"), None);
        assert_eq!(license("license = [\"MIT\"]"), None);
        assert_eq!(license("license = { id = \"MIT\" }"), None);
    }

    #[test]
    fn reads_dev_dependencies() {
        let base =
            "[pome]\nname = \"github.com/acme/x\"\nversion = \"0.1.0\"\nemela = \"0.22.0\"\n";
        let m = Manifest::parse(&format!(
            "{base}[dev-dependencies]\n\"github.com/emela-lang/brix\" = \"v0.2.0\"\n"
        ))
        .unwrap();
        let brix = SourcePath::parse("github.com/emela-lang/brix").unwrap();
        assert_eq!(m.dev_dependencies[&brix].version.as_str(), "v0.2.0");
        assert!(m.dependencies.is_empty());
        let both = Manifest::parse(&format!(
            "{base}[dependencies]\n\"github.com/emela-lang/brix\" = \"v0.2.0\"\n\n[dev-dependencies]\n\"github.com/emela-lang/brix\" = \"v0.2.0\"\n"
        ))
        .unwrap_err();
        assert_eq!(both, ManifestError::InBoth(brix));
    }

    /// Each form of a dependency reports its own mistakes.
    #[test]
    fn reports_what_is_wrong_in_a_dependency() {
        let base = "[pome]\nname = \"github.com/acme/x\"\nversion = \"0.1.0\"\nemela = \"0.22.0\"\n\n[dependencies]\n";
        let not_a_tag = "invalid version `1.2.0`: expected a semver tag such as `v1.2.3`";
        for (value, expected) in [
            ("\"1.2.0\"", not_a_tag),
            ("{ version = \"1.2.0\" }", not_a_tag),
            ("{ module = \"Http\" }", "missing field `version`"),
            (
                "{ version = \"v1.2.0\", module = 1 }",
                "invalid type: integer `1`, expected a string",
            ),
            (
                "[\"v1.2.0\"]",
                "expected a version such as `v1.2.3`, or a table with `version`",
            ),
        ] {
            let error = Manifest::parse(&format!("{base}\"github.com/acme/http\" = {value}\n"))
                .unwrap_err()
                .to_string();
            assert!(error.contains(expected), "{value}: {error}");
        }
    }

    /// `[pome.manifest]`: the values of `[experimental]` are booleans; a value that is not a
    /// boolean has no effect, and does not fail the parse. Unknown names are kept (emela-driver
    /// reports them).
    #[test]
    fn reads_experimental() {
        let base =
            "[pome]\nname = \"github.com/acme/x\"\nversion = \"0.1.0\"\nemela = \"0.29.0\"\n";
        let experimental = |rest: &str| {
            Manifest::parse(&format!("{base}{rest}"))
                .unwrap()
                .experimental
        };
        assert!(experimental("").is_empty());
        assert_eq!(
            experimental("\n[experimental]\nsome-feature = true\nother = false\nbad = \"yes\"\n"),
            BTreeMap::from([
                ("other".to_string(), false),
                ("some-feature".to_string(), true),
            ])
        );
        // A top-level `experimental` that is not a table.
        let m = Manifest::parse(&format!("experimental = 1\n{base}")).unwrap();
        assert!(m.experimental.is_empty());
    }
}
