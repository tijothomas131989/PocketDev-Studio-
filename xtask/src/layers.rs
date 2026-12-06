//! Clean Architecture dependency-rule enforcement.
//!
//! A crate's layer comes from its location in the repository:
//!
//! | Path                      | Layer          |
//! |---------------------------|----------------|
//! | `crates/domain/*`         | Domain         |
//! | `crates/application/*`    | Application    |
//! | `crates/infrastructure/*` | Infrastructure |
//! | `crates/presentation/*`   | Presentation   |
//! | `crates/platform/*`       | Platform       |
//! | `apps/*`                  | App (composition root) |
//! | `spikes/*`                | Spike (throwaway experiments, Part 4 S1) |
//! | `xtask`                   | Tooling        |
//!
//! Rules checked:
//! 1. Internal dependencies must follow [`allowed`] (dependencies point inward).
//! 2. Domain and Application may use only allowlisted third-party crates, so
//!    no runtime, UI, database or OS dependency can leak into the core.
//! 3. Every crate inherits `[workspace.lints]` (which denies `unsafe`),
//!    except Platform crates, which own audited FFI shims.
//! 4. Domain, Application, Infrastructure and Tooling crates must also declare
//!    `#![forbid(unsafe_code)]` at the crate root, which cannot be overridden.
//!    Presentation and App crates host Slint-generated code and rely on deny.
//! 5. Spikes may use any layer and each other, but nothing else may depend
//!    on a spike, so experiments never become part of the product by accident.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    Domain,
    Application,
    Infrastructure,
    Presentation,
    Platform,
    App,
    Spike,
    Tooling,
}

impl fmt::Display for Layer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// Third-party crates allowed in the pure core layers.
/// `vte` (escape-sequence state machine) and `unicode-width` (character
/// widths) are pure computation with no I/O; the terminal model needs them.
const DOMAIN_EXTERNAL_ALLOW: &[&str] = &["thiserror", "serde", "vte", "unicode-width"];
/// `tracing` is a pure logging facade (no I/O); subscribers live in infrastructure.
/// `zeroize` lets ports hand over key material that is wiped on drop.
const APPLICATION_EXTERNAL_ALLOW: &[&str] = &["thiserror", "serde", "tracing", "zeroize"];

/// The dependency rule. `from` may depend on `to`.
pub fn allowed(from: Layer, to: Layer) -> bool {
    use Layer::{App, Application, Domain, Infrastructure, Platform, Presentation, Spike, Tooling};
    match from {
        Domain => to == Domain,
        Application => matches!(to, Domain | Application),
        Infrastructure => matches!(to, Domain | Application | Infrastructure | Platform),
        Presentation => matches!(to, Domain | Application | Presentation),
        Platform => matches!(to, Domain | Application | Platform),
        App => !matches!(to, App | Spike | Tooling),
        Spike => to != Tooling,
        Tooling => false,
    }
}

#[derive(Debug, Clone)]
pub struct Dep {
    pub name: String,
    pub internal: bool,
    pub dev_only: bool,
}

#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    /// Path relative to the workspace root, using `/` separators.
    pub rel_path: String,
    pub deps: Vec<Dep>,
    pub uses_workspace_lints: bool,
    /// The crate root contains `#![forbid(unsafe_code)]`.
    pub forbids_unsafe: bool,
}

/// Layers whose crates must hard-forbid `unsafe`.
fn must_forbid_unsafe(layer: Layer) -> bool {
    matches!(
        layer,
        Layer::Domain | Layer::Application | Layer::Infrastructure | Layer::Tooling
    )
}

pub fn layer_of(rel_path: &str) -> Option<Layer> {
    let mut parts = rel_path.split('/');
    match (parts.next(), parts.next()) {
        (Some("crates"), Some("domain")) => Some(Layer::Domain),
        (Some("crates"), Some("application")) => Some(Layer::Application),
        (Some("crates"), Some("infrastructure")) => Some(Layer::Infrastructure),
        (Some("crates"), Some("presentation")) => Some(Layer::Presentation),
        (Some("crates"), Some("platform")) => Some(Layer::Platform),
        (Some("apps"), Some(_)) => Some(Layer::App),
        (Some("spikes"), Some(_)) => Some(Layer::Spike),
        (Some("xtask"), _) => Some(Layer::Tooling),
        _ => None,
    }
}

pub fn check(packages: &[Package]) -> Vec<String> {
    let mut violations = Vec::new();
    let layer_by_name = |name: &str| {
        packages
            .iter()
            .find(|p| p.name == name)
            .and_then(|p| layer_of(&p.rel_path))
    };

    for pkg in packages {
        let Some(layer) = layer_of(&pkg.rel_path) else {
            violations.push(format!(
                "{} at '{}' is outside every layer folder (crates/<layer>/, apps/, spikes/, xtask)",
                pkg.name, pkg.rel_path
            ));
            continue;
        };

        if !pkg.uses_workspace_lints && layer != Layer::Platform {
            violations.push(format!(
                "{} ({layer}) must declare `[lints] workspace = true` (unsafe is forbidden outside crates/platform)",
                pkg.name
            ));
        }

        if must_forbid_unsafe(layer) && !pkg.forbids_unsafe {
            violations.push(format!(
                "{} ({layer}) must start its crate root with `#![forbid(unsafe_code)]`",
                pkg.name
            ));
        }

        let external_allow = match layer {
            Layer::Domain => Some(DOMAIN_EXTERNAL_ALLOW),
            Layer::Application => Some(APPLICATION_EXTERNAL_ALLOW),
            _ => None,
        };

        for dep in &pkg.deps {
            if dep.internal {
                match layer_by_name(&dep.name) {
                    Some(to) if !allowed(layer, to) => violations.push(format!(
                        "{} ({layer}) depends on {} ({to}): dependencies must point inward",
                        pkg.name, dep.name
                    )),
                    None => violations.push(format!(
                        "{} depends on path crate {} which is not a workspace member",
                        pkg.name, dep.name
                    )),
                    Some(_) => {}
                }
            } else if let Some(allow) = external_allow
                && !dep.dev_only
                && !allow.contains(&dep.name.as_str())
            {
                violations.push(format!(
                    "{} ({layer}) uses third-party crate '{}'; the core layers allow only {:?}",
                    pkg.name, dep.name, allow
                ));
            }
        }
    }
    violations
}

// ── cargo metadata loading ───────────────────────────────────────────────

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<MetaPackage>,
    workspace_members: Vec<String>,
}

#[derive(Deserialize)]
struct MetaPackage {
    id: String,
    name: String,
    manifest_path: String,
    dependencies: Vec<MetaDep>,
    targets: Vec<MetaTarget>,
}

#[derive(Deserialize)]
struct MetaTarget {
    kind: Vec<String>,
    src_path: String,
}

#[derive(Deserialize)]
struct MetaDep {
    name: String,
    kind: Option<String>,
    path: Option<String>,
}

pub fn load_packages(metadata_json: &[u8], root: &Path) -> Result<Vec<Package>, String> {
    let meta: Metadata = serde_json::from_slice(metadata_json)
        .map_err(|e| format!("unexpected cargo metadata format: {e}"))?;
    let members: BTreeSet<&str> = meta.workspace_members.iter().map(String::as_str).collect();

    let mut out = Vec::new();
    for p in meta
        .packages
        .into_iter()
        .filter(|p| members.contains(p.id.as_str()))
    {
        let manifest = Path::new(&p.manifest_path);
        let dir = manifest.parent().unwrap_or(manifest);
        let rel_path = dir
            .strip_prefix(root)
            .map_err(|_| format!("{} is outside the workspace root", p.name))?
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let manifest_text = std::fs::read_to_string(manifest)
            .map_err(|e| format!("cannot read {}: {e}", manifest.display()))?;
        // Crate roots: the lib target if present, otherwise every bin target.
        let roots: Vec<&MetaTarget> = {
            let libs: Vec<_> = p
                .targets
                .iter()
                .filter(|t| t.kind.iter().any(|k| k.ends_with("lib")))
                .collect();
            if libs.is_empty() {
                p.targets
                    .iter()
                    .filter(|t| t.kind.iter().any(|k| k == "bin"))
                    .collect()
            } else {
                libs
            }
        };
        let mut forbids_unsafe = !roots.is_empty();
        for t in roots {
            let src = std::fs::read_to_string(&t.src_path)
                .map_err(|e| format!("cannot read {}: {e}", t.src_path))?;
            forbids_unsafe &= declares_forbid_unsafe(&src);
        }
        out.push(Package {
            forbids_unsafe,
            name: p.name,
            rel_path,
            uses_workspace_lints: uses_workspace_lints(&manifest_text)?,
            deps: p
                .dependencies
                .into_iter()
                .map(|d| Dep {
                    name: d.name,
                    internal: d.path.is_some(),
                    dev_only: d.kind.as_deref() == Some("dev"),
                })
                .collect(),
        });
    }
    Ok(out)
}

fn declares_forbid_unsafe(src: &str) -> bool {
    src.lines()
        .map(str::trim)
        .any(|l| l == "#![forbid(unsafe_code)]")
}

fn uses_workspace_lints(manifest: &str) -> Result<bool, String> {
    let value: toml::Table = manifest
        .parse()
        .map_err(|e| format!("invalid Cargo.toml: {e}"))?;
    Ok(value
        .get("lints")
        .and_then(|l| l.get("workspace"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(name: &str, path: &str, deps: &[(&str, bool)]) -> Package {
        Package {
            name: name.into(),
            rel_path: path.into(),
            uses_workspace_lints: true,
            forbids_unsafe: true,
            deps: deps
                .iter()
                .map(|(n, internal)| Dep {
                    name: (*n).into(),
                    internal: *internal,
                    dev_only: false,
                })
                .collect(),
        }
    }

    fn healthy() -> Vec<Package> {
        vec![
            pkg(
                "pd-core",
                "crates/domain/pd-core",
                &[("thiserror", false), ("serde", false)],
            ),
            pkg(
                "pd-ports",
                "crates/application/pd-ports",
                &[("pd-core", true)],
            ),
            pkg(
                "pd-storage",
                "crates/infrastructure/pd-storage",
                &[("pd-ports", true), ("rusqlite", false)],
            ),
            pkg(
                "pd-ui-slint",
                "crates/presentation/pd-ui-slint",
                &[("pd-ports", true), ("slint", false)],
            ),
            pkg(
                "app",
                "apps/desktop",
                &[("pd-storage", true), ("pd-ui-slint", true)],
            ),
            pkg("xtask", "xtask", &[("serde_json", false)]),
        ]
    }

    #[test]
    fn healthy_workspace_passes() {
        assert_eq!(check(&healthy()), Vec::<String>::new());
    }

    #[test]
    fn domain_depending_outward_is_rejected() {
        let mut ws = healthy();
        ws[0].deps.push(Dep {
            name: "pd-ports".into(),
            internal: true,
            dev_only: false,
        });
        let v = check(&ws);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("pd-core (Domain) depends on pd-ports (Application)"));
    }

    #[test]
    fn presentation_cannot_touch_infrastructure() {
        let mut ws = healthy();
        ws[3].deps.push(Dep {
            name: "pd-storage".into(),
            internal: true,
            dev_only: false,
        });
        assert!(
            check(&ws)
                .iter()
                .any(|v| v.contains("pd-ui-slint (Presentation) depends on pd-storage"))
        );
    }

    #[test]
    fn core_layers_reject_unlisted_third_party_crates() {
        let mut ws = healthy();
        ws[0].deps.push(Dep {
            name: "tokio".into(),
            internal: false,
            dev_only: false,
        });
        ws[1].deps.push(Dep {
            name: "slint".into(),
            internal: false,
            dev_only: false,
        });
        let v = check(&ws);
        assert_eq!(v.len(), 2, "{v:?}");
        // dev-only test helpers are fine
        let mut ws = healthy();
        ws[0].deps.push(Dep {
            name: "proptest".into(),
            internal: false,
            dev_only: true,
        });
        assert!(check(&ws).is_empty());
    }

    #[test]
    fn missing_workspace_lints_is_rejected_except_platform() {
        let mut ws = healthy();
        ws[0].uses_workspace_lints = false;
        assert_eq!(check(&ws).len(), 1);
        let mut ws = healthy();
        let mut shim = pkg(
            "pd-platform-android",
            "crates/platform/pd-platform-android",
            &[("pd-ports", true)],
        );
        shim.uses_workspace_lints = false;
        ws.push(shim);
        assert!(check(&ws).is_empty());
    }

    #[test]
    fn core_crates_must_hard_forbid_unsafe() {
        let mut ws = healthy();
        ws[2].forbids_unsafe = false; // infrastructure
        ws[3].forbids_unsafe = false; // presentation: allowed (Slint-generated code)
        ws[4].forbids_unsafe = false; // app: allowed
        let v = check(&ws);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("pd-storage (Infrastructure) must start its crate root"));
        assert!(declares_forbid_unsafe(
            "//! doc\n#![forbid(unsafe_code)]\nfn f() {}"
        ));
        assert!(!declares_forbid_unsafe(
            "// #![forbid(unsafe_code)] is not enough"
        ));
    }

    #[test]
    fn spikes_may_use_anything_but_nothing_may_use_a_spike() {
        let mut ws = healthy();
        ws.push(pkg(
            "spike-a",
            "spikes/a",
            &[("pd-storage", true), ("app", true)],
        ));
        ws.push(pkg("spike-b", "spikes/b", &[("spike-a", true)]));
        assert_eq!(check(&ws), Vec::<String>::new());
        ws[4].deps.push(Dep {
            name: "spike-a".into(),
            internal: true,
            dev_only: false,
        });
        let v = check(&ws);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(
            v[0].contains("app (App) depends on spike-a (Spike)"),
            "{v:?}"
        );
    }

    #[test]
    fn unclassified_location_is_rejected() {
        let mut ws = healthy();
        ws.push(pkg("stray", "misc/stray", &[]));
        assert!(check(&ws)[0].contains("outside every layer folder"));
    }

    #[test]
    fn rule_table_core_invariants() {
        use Layer::*;
        let all = [
            Domain,
            Application,
            Infrastructure,
            Presentation,
            Platform,
            App,
            Spike,
            Tooling,
        ];
        for l in all {
            assert_eq!(allowed(App, l), !matches!(l, App | Spike | Tooling));
            assert!(
                !allowed(l, App) || l == Spike,
                "{l} may not depend on a composition root"
            );
            assert!(
                !allowed(l, Spike) || l == Spike,
                "{l} may not depend on a spike"
            );
            assert_eq!(allowed(Spike, l), l != Tooling);
            assert!(
                !allowed(l, Tooling),
                "{l} may not depend on repository tooling"
            );
        }
        assert!(!allowed(Domain, Application));
        assert!(!allowed(Application, Infrastructure));
        assert!(!allowed(Presentation, Platform));
    }

    #[test]
    fn workspace_lints_detection() -> Result<(), String> {
        assert!(uses_workspace_lints(
            "[package]\nname='a'\n[lints]\nworkspace = true\n"
        )?);
        assert!(!uses_workspace_lints("[package]\nname='a'\n")?);
        Ok(())
    }
}
