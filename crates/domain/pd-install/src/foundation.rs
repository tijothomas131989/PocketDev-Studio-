//! The Linux foundation (Stage 6): the developer tools PocketDev installs
//! into a fresh Ubuntu, and the steps that install them.
//!
//! The packages come from Ubuntu's own archive with `apt`, which checks
//! every package against the archive's signed index. Their exact versions
//! are whatever the release's updates hold when the user sets them up: apt
//! has no way to pin a set of versions that stays installable, so the
//! release (Ubuntu 24.04, pinned in the catalogue) is the pin.

/// The packages, in the order they are listed to the user.
pub const FOUNDATION_PACKAGES: &[&str] = &[
    // HTTPS downloads from inside the guest (git, curl, pip).
    "ca-certificates",
    "curl",
    "git",
    // gcc, g++, make and the C library's headers.
    "build-essential",
    "python3",
    // Ubuntu's .bashrc and git use a pager.
    "less",
];

/// One step of the set-up: a `sh -c` script run as root in the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupStep {
    /// What the user sees while it runs ("Installing 6 packages").
    pub label: String,
    pub script: String,
}

/// Debconf asks nothing, and apt keeps quiet except for problems.
const APT_ENV: &str = "DEBIAN_FRONTEND=noninteractive";

/// The steps that set up the foundation. Each is safe to run again: a
/// second set-up only updates what is already there.
#[must_use]
pub fn foundation_steps() -> Vec<SetupStep> {
    vec![
        SetupStep {
            label: "Updating the package lists".into(),
            script: format!("{APT_ENV} apt-get update -q"),
        },
        SetupStep {
            label: format!("Installing {} packages", FOUNDATION_PACKAGES.len()),
            script: format!(
                "{APT_ENV} apt-get install -y -q --no-install-recommends {}",
                FOUNDATION_PACKAGES.join(" ")
            ),
        },
        SetupStep {
            // The downloaded .deb files are not needed once installed.
            label: "Cleaning up".into(),
            script: "apt-get clean".into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_update_install_and_clean_up() {
        let steps = foundation_steps();
        assert_eq!(
            steps.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
            [
                "Updating the package lists",
                "Installing 6 packages",
                "Cleaning up"
            ]
        );
        let install = &steps[1].script;
        for package in FOUNDATION_PACKAGES {
            assert!(install.contains(package), "{package}");
        }
        // Nothing may stop to ask a question: no terminal is attached.
        assert!(install.contains("-y") && install.starts_with("DEBIAN_FRONTEND=noninteractive"));
    }

    #[test]
    fn package_names_are_plain() {
        for package in FOUNDATION_PACKAGES {
            assert!(
                package
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+-.".contains(c)),
                "{package}"
            );
        }
    }
}
