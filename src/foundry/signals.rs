//! Standard Signal Catalog
//!
//! Backed by `sysprims-catalog` (compiled-in static tables generated from the
//! pinned `process-catalog/v0` export) and `sysprims-signal` (target-ABI
//! verified signal constants). No runtime YAML parsing is performed.
//!
//! ## Example
//!
//! ```rust
//! use rsfulmen::foundry::signals::{
//!     lookup_signal, lookup_signal_by_id, resolve_signal, get_signal_number,
//!     get_exit_code, SIGTERM, SIGINT,
//! };
//!
//! assert_eq!(SIGTERM, 15);
//! assert_eq!(SIGINT, 2);
//!
//! let sig = lookup_signal("SIGTERM").unwrap();
//! assert_eq!(sig.id, "term");
//!
//! let sig = lookup_signal_by_id("int").unwrap();
//! assert_eq!(sig.name, "SIGINT");
//!
//! assert_eq!(resolve_signal("term").unwrap().name, "SIGTERM");
//! assert_eq!(get_signal_number("SIGTERM"), Some(15));
//! #[cfg(unix)]
//! assert_eq!(get_exit_code("SIGTERM"), Some(143));
//! #[cfg(windows)]
//! assert_eq!(get_exit_code("SIGTERM"), None);
//! ```

pub use sysprims_catalog::{
    darwin, freebsd, linux, signal_by_id, signal_by_name, signals, windows_console_events,
    CatalogError, CatalogSource, DoubleTapDefaults, Platform, PlatformSupport, Signal,
    SignalCapabilities, UnixSupport, UnixTriple, WindowsConsoleEvent, WindowsMapping,
    WindowsSupport, SIGNALS_CATALOG_VERSION, SOURCE,
};
pub use sysprims_signal::{
    SIGALRM, SIGHUP, SIGINT, SIGKILL, SIGPIPE, SIGQUIT, SIGTERM, SIGUSR1, SIGUSR2,
};

// Conventional Linux-profile shell exit-code constants (`128 + N`).
// For target-specific shell presentation codes (e.g., SIGUSR1/SIGUSR2 on
// Darwin/FreeBSD), use [`get_exit_code`] or [`get_exit_code_for_platform`].
/// Exit code for SIGTERM (128 + 15 = 143)
pub const EXIT_SIGTERM: i32 = sysprims_catalog::exit_codes::EXIT_SIGNAL_TERM;
/// Exit code for SIGINT (128 + 2 = 130)
pub const EXIT_SIGINT: i32 = sysprims_catalog::exit_codes::EXIT_SIGNAL_INT;
/// Exit code for SIGHUP (128 + 1 = 129)
pub const EXIT_SIGHUP: i32 = sysprims_catalog::exit_codes::EXIT_SIGNAL_HUP;
/// Exit code for SIGQUIT (128 + 3 = 131)
pub const EXIT_SIGQUIT: i32 = sysprims_catalog::exit_codes::EXIT_SIGNAL_QUIT;
/// Exit code for SIGPIPE (128 + 13 = 141)
pub const EXIT_SIGPIPE: i32 = sysprims_catalog::exit_codes::EXIT_SIGNAL_PIPE;
/// Exit code for SIGALRM (128 + 14 = 142)
pub const EXIT_SIGALRM: i32 = sysprims_catalog::exit_codes::EXIT_SIGNAL_ALRM;
/// Exit code for SIGUSR1 on Linux (128 + 10 = 138; 158 on Darwin/FreeBSD)
pub const EXIT_SIGUSR1: i32 = sysprims_catalog::exit_codes::EXIT_SIGNAL_USR1;
/// Exit code for SIGUSR2 on Linux (128 + 12 = 140; 159 on Darwin/FreeBSD)
pub const EXIT_SIGUSR2: i32 = sysprims_catalog::exit_codes::EXIT_SIGNAL_USR2;
/// Exit code for SIGKILL (128 + 9 = 137)
pub const EXIT_SIGKILL: i32 = sysprims_catalog::exit_codes::EXIT_SIGNAL_KILL;

/// Look up a signal by its exact canonical POSIX name (e.g., `"SIGTERM"`).
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::lookup_signal;
///
/// let sig = lookup_signal("SIGTERM").unwrap();
/// assert_eq!(sig.id, "term");
/// ```
pub fn lookup_signal(name: &str) -> Option<&'static Signal> {
    sysprims_catalog::signal_by_name(name)
}

/// Look up a signal by its exact short id (e.g., `"term"`).
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::lookup_signal_by_id;
///
/// let sig = lookup_signal_by_id("int").unwrap();
/// assert_eq!(sig.name, "SIGINT");
/// ```
pub fn lookup_signal_by_id(id: &str) -> Option<&'static Signal> {
    sysprims_catalog::signal_by_id(id)
}

/// Look up a signal by its native number on the current compile target.
///
/// Returns `None` on Windows (which has no POSIX signal numbers) or on targets
/// outside the catalog. For explicit cross-platform lookup, use
/// [`sysprims_catalog::resolve_signal_number`].
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::lookup_signal_by_number;
///
/// #[cfg(unix)]
/// assert_eq!(lookup_signal_by_number(15).unwrap().name, "SIGTERM");
/// ```
pub fn lookup_signal_by_number(number: i32) -> Option<&'static Signal> {
    let platform = Platform::current()?;
    sysprims_catalog::resolve_signal_number(platform, number).ok()
}

/// List all signals in contract order (sorted by `id` ascending).
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::list_signals;
///
/// assert!(list_signals().len() >= 8);
/// ```
pub fn list_signals() -> &'static [Signal] {
    sysprims_catalog::signals()
}

/// Total number of signals in the catalog.
pub fn signal_count() -> usize {
    sysprims_catalog::signals().len()
}

/// Resolve a user-supplied signal name (case-insensitive, trimmed).
///
/// Accepts canonical names (`"SIGTERM"`), aliases (`"TERM"`), or ids (`"term"`).
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::resolve_signal;
///
/// assert_eq!(resolve_signal("TERM").unwrap().name, "SIGTERM");
/// assert_eq!(resolve_signal(" sigint ").unwrap().name, "SIGINT");
/// ```
pub fn resolve_signal(name: &str) -> Option<&'static Signal> {
    sysprims_catalog::resolve_signal_name(name).ok()
}

/// List all canonical signal names in contract order.
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::list_signal_names;
///
/// let names = list_signal_names();
/// assert!(names.contains(&"SIGTERM"));
/// ```
pub fn list_signal_names() -> Vec<&'static str> {
    sysprims_catalog::signals().iter().map(|s| s.name).collect()
}

/// Maximum accepted byte length for glob patterns passed to [`match_signal_names`].
///
/// Patterns longer than this cap return an empty vector to bound CPU work on
/// untrusted inputs.
pub const MAX_SIGNAL_GLOB_PATTERN: usize = 64;

/// Return canonical signal names matching a glob pattern (`*` and `?`),
/// ASCII case-insensitive, in contract order.
///
/// Patterns exceeding [`MAX_SIGNAL_GLOB_PATTERN`] bytes after trimming return
/// an empty list.
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::match_signal_names;
///
/// let matches = match_signal_names("SIGUSR*");
/// assert!(matches.contains(&"SIGUSR1"));
/// assert!(matches.contains(&"SIGUSR2"));
/// ```
pub fn match_signal_names(pattern: &str) -> Vec<&'static str> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_SIGNAL_GLOB_PATTERN {
        return Vec::new();
    }
    sysprims_catalog::match_signal_names(trimmed)
}

/// Check whether a signal is supported (native on Unix, mapped on Windows) on
/// the current compile target.
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::is_signal_supported;
///
/// assert!(is_signal_supported("SIGTERM"));
/// assert!(is_signal_supported("SIGINT"));
/// ```
pub fn is_signal_supported(signal_name: &str) -> bool {
    let Some(sig) = resolve_signal(signal_name) else {
        return false;
    };
    let Some(platform) = Platform::current() else {
        return false;
    };
    match platform {
        Platform::Linux => sig.platform_support.linux == UnixSupport::Native,
        Platform::Darwin => sig.platform_support.darwin == UnixSupport::Native,
        Platform::FreeBsd => sig.platform_support.freebsd == UnixSupport::Native,
        Platform::Windows => sig.platform_support.windows == WindowsSupport::Mapped,
    }
}

/// Get the `128 + N` shell presentation exit code for a signal on the current
/// Unix target. Returns `None` on Windows or unknown signals.
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::get_exit_code;
///
/// #[cfg(unix)]
/// assert_eq!(get_exit_code("SIGTERM"), Some(143));
/// ```
pub fn get_exit_code(signal_name: &str) -> Option<i32> {
    let platform = Platform::current()?;
    get_exit_code_for_platform(signal_name, platform)
}

/// Get the `128 + N` shell presentation exit code for a signal on an explicit
/// [`Platform`]. Returns `None` for [`Platform::Windows`] or unknown signals.
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::{get_exit_code_for_platform, Platform};
///
/// assert_eq!(get_exit_code_for_platform("SIGUSR1", Platform::Linux), Some(138));
/// assert_eq!(get_exit_code_for_platform("SIGUSR1", Platform::Darwin), Some(158));
/// assert_eq!(get_exit_code_for_platform("SIGTERM", Platform::Windows), None);
/// ```
pub fn get_exit_code_for_platform(signal_name: &str, platform: Platform) -> Option<i32> {
    let sig = resolve_signal(signal_name)?;
    sysprims_catalog::shell_signal_exit_code(sig.id, platform).ok()
}

/// Candidate signal whose `128 + N` shell presentation equals `exit_code` on
/// the current target.
///
/// Note that this is a lossy shell convention, not proof of signal termination.
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::signal_from_exit_code;
///
/// #[cfg(unix)]
/// assert_eq!(signal_from_exit_code(143).unwrap().name, "SIGTERM");
/// ```
pub fn signal_from_exit_code(exit_code: i32) -> Option<&'static Signal> {
    let platform = Platform::current()?;
    sysprims_catalog::interpret_observed_exit(
        sysprims_catalog::ObservedTermination::Exited(exit_code),
        platform,
    )
    .candidate_shell_presentation_signal
}

/// Get the native signal number for a signal name on the compile target.
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::get_signal_number;
///
/// assert_eq!(get_signal_number("SIGTERM"), Some(15));
/// ```
pub fn get_signal_number(signal_name: &str) -> Option<i32> {
    sysprims_signal::get_signal_number(signal_name)
}

/// Get the native signal number for a signal name on an explicit [`Platform`].
///
/// Returns `None` on [`Platform::Windows`] (no POSIX numbers) or unknown signals.
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::signals::{get_signal_number_for_platform, Platform};
///
/// assert_eq!(get_signal_number_for_platform("SIGUSR1", Platform::Linux), Some(10));
/// assert_eq!(get_signal_number_for_platform("SIGUSR1", Platform::Darwin), Some(30));
/// assert_eq!(get_signal_number_for_platform("SIGUSR1", Platform::Windows), None);
/// ```
pub fn get_signal_number_for_platform(signal_name: &str, platform: Platform) -> Option<i32> {
    resolve_signal(signal_name)?.number(platform)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lookup_and_resolve() {
        let term = lookup_signal("SIGTERM").expect("SIGTERM");
        assert_eq!(term.id, "term");
        assert_eq!(lookup_signal_by_id("term"), Some(term));
        assert_eq!(resolve_signal("term"), Some(term));
        assert_eq!(resolve_signal("TERM"), Some(term));
        assert_eq!(resolve_signal("  sigterm  "), Some(term));
        assert!(resolve_signal("NOTASIGNAL").is_none());
    }

    #[test]
    fn test_platform_specific_numbers() {
        assert_eq!(
            get_signal_number_for_platform("SIGUSR1", Platform::Linux),
            Some(10)
        );
        assert_eq!(
            get_signal_number_for_platform("SIGUSR1", Platform::Darwin),
            Some(30)
        );
        assert_eq!(
            get_signal_number_for_platform("SIGUSR1", Platform::FreeBsd),
            Some(30)
        );
        assert_eq!(
            get_signal_number_for_platform("SIGUSR1", Platform::Windows),
            None
        );
    }

    #[test]
    fn test_platform_exit_codes() {
        assert_eq!(
            get_exit_code_for_platform("SIGTERM", Platform::Linux),
            Some(143)
        );
        assert_eq!(
            get_exit_code_for_platform("SIGUSR1", Platform::Linux),
            Some(138)
        );
        assert_eq!(
            get_exit_code_for_platform("SIGUSR1", Platform::Darwin),
            Some(158)
        );
        assert_eq!(
            get_exit_code_for_platform("SIGTERM", Platform::Windows),
            None
        );
    }

    #[test]
    fn test_glob_matching() {
        let matches = match_signal_names("SIGUSR*");
        assert_eq!(matches, vec!["SIGUSR1", "SIGUSR2"]);
        assert!(match_signal_names("").is_empty());

        let exact_cap = format!("SIGTERM{}", "*".repeat(MAX_SIGNAL_GLOB_PATTERN - 7));
        assert_eq!(exact_cap.len(), MAX_SIGNAL_GLOB_PATTERN);
        assert_eq!(match_signal_names(&exact_cap), vec!["SIGTERM"]);

        let over_cap = "*".repeat(MAX_SIGNAL_GLOB_PATTERN + 1);
        assert!(match_signal_names(&over_cap).is_empty());
        assert!(match_signal_names(&"*".repeat(4096)).is_empty());
    }

    #[test]
    fn test_catalog_count_and_names() {
        assert_eq!(signal_count(), list_signals().len());
        assert!(signal_count() >= 9);
        assert!(list_signal_names().contains(&"SIGTERM"));
        assert!(is_signal_supported("SIGTERM"));
        assert!(!is_signal_supported("NOPE"));
    }

    #[test]
    #[cfg(unix)]
    fn test_unix_number_and_exit_roundtrip() {
        assert_eq!(lookup_signal_by_number(SIGTERM).unwrap().name, "SIGTERM");
        assert_eq!(signal_from_exit_code(143).unwrap().name, "SIGTERM");
        assert_eq!(get_exit_code("SIGTERM"), Some(143));
    }
}
