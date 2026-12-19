//! Standard Exit Code Catalog
//!
//! Backed by `sysprims-catalog` (compiled-in static tables generated from the
//! pinned `process-catalog/v0` export; no runtime YAML parsing).
//!
//! ## Example
//!
//! ```rust
//! use rsfulmen::foundry::exit_codes::{lookup_exit_code, EXIT_SUCCESS, EXIT_FAILURE};
//!
//! assert_eq!(EXIT_SUCCESS, 0);
//! assert_eq!(EXIT_FAILURE, 1);
//!
//! let not_found = lookup_exit_code(404);
//! assert!(not_found.is_none()); // HTTP status != exit code
//!
//! let ok = lookup_exit_code(0).unwrap();
//! assert_eq!(ok.name, "EXIT_SUCCESS");
//! ```

pub use sysprims_catalog::exit_codes::*;
pub use sysprims_catalog::{
    bsd_sysexits, compare_profile_code, exit_categories, exit_code, exit_code_by_name,
    exit_code_table, interpret_observed_exit, map_bsd_to_fulmen, map_fulmen_to_bsd,
    shell_presentation, shell_signal_exit_code, BsdCode, BsdSysexits, BsdToFulmen, CatalogError,
    CompatibilityNote, ExitCategory, ExitCode, ExitInterpretation, ExitProfile, FulmenToBsd,
    MappedCode, MappingQuality, NumericCoincidence, ObservedTermination, ProfileComparison,
    ShellPresentation, ShellProjection,
};

/// Look up an exit code by its numeric value.
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::exit_codes::lookup_exit_code;
///
/// let success = lookup_exit_code(0).unwrap();
/// assert_eq!(success.name, "EXIT_SUCCESS");
/// ```
pub fn lookup_exit_code(code: i32) -> Option<&'static ExitCode> {
    sysprims_catalog::exit_code(code).ok()
}

/// Get the symbolic name for an exit code.
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::exit_codes::get_exit_name;
///
/// assert_eq!(get_exit_name(0), Some("EXIT_SUCCESS"));
/// assert_eq!(get_exit_name(1), Some("EXIT_FAILURE"));
/// ```
pub fn get_exit_name(code: i32) -> Option<&'static str> {
    lookup_exit_code(code).map(|e| e.name)
}

/// List all exit codes belonging to a category id (`"standard"`, `"signals"`, ...).
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::exit_codes::list_by_category;
///
/// let standard = list_by_category("standard");
/// assert!(standard.iter().any(|e| e.code == 0));
/// ```
pub fn list_by_category(category_id: &str) -> Vec<&'static ExitCode> {
    sysprims_catalog::exit_code_table()
        .iter()
        .filter(|e| e.category == category_id)
        .collect()
}

/// List all exit codes in the catalog.
pub fn list_exit_codes() -> &'static [ExitCode] {
    sysprims_catalog::exit_code_table()
}

/// Check if an exit code indicates success (code 0).
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::exit_codes::is_success;
///
/// assert!(is_success(0));
/// assert!(!is_success(1));
/// ```
pub fn is_success(code: i32) -> bool {
    code == 0
}

/// Check if an exit code is in the shell signal presentation range (128+).
///
/// Note that an exit code in `128..` is a lossy shell convention and does not
/// prove signal termination; see [`interpret_observed_exit`].
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::exit_codes::is_signal_exit;
///
/// assert!(is_signal_exit(130)); // SIGINT
/// assert!(is_signal_exit(143)); // SIGTERM
/// assert!(!is_signal_exit(1));
/// ```
pub fn is_signal_exit(code: i32) -> bool {
    code >= 128
}

/// Extract `code - 128` for codes in the shell signal presentation range (128+).
///
/// # Example
///
/// ```rust
/// use rsfulmen::foundry::exit_codes::get_signal_from_exit;
///
/// assert_eq!(get_signal_from_exit(130), Some(2)); // SIGINT
/// assert_eq!(get_signal_from_exit(143), Some(15)); // SIGTERM
/// assert_eq!(get_signal_from_exit(1), None); // Not a signal exit
/// ```
pub fn get_signal_from_exit(code: i32) -> Option<i32> {
    if code >= 128 {
        Some(code - 128)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lookup_exit_success() {
        let code = lookup_exit_code(0).expect("0 should exist");
        assert_eq!(code.code, 0);
        assert_eq!(code.name, "EXIT_SUCCESS");
        assert_eq!(code.category, "standard");
    }

    #[test]
    fn test_lookup_exit_failure() {
        let code = lookup_exit_code(1).expect("1 should exist");
        assert_eq!(code.code, 1);
        assert_eq!(code.name, "EXIT_FAILURE");
    }

    #[test]
    fn test_lookup_signal_term() {
        let code = lookup_exit_code(143).expect("143 should exist");
        assert_eq!(code.name, "EXIT_SIGNAL_TERM");
        assert_eq!(code.category, "signals");
    }

    #[test]
    fn test_lookup_not_found() {
        assert!(lookup_exit_code(999).is_none());
    }

    #[test]
    fn test_get_exit_name() {
        assert_eq!(get_exit_name(0), Some("EXIT_SUCCESS"));
        assert_eq!(get_exit_name(1), Some("EXIT_FAILURE"));
        assert_eq!(get_exit_name(124), Some("EXIT_TIMEOUT"));
        assert_eq!(get_exit_name(999), None);
    }

    #[test]
    fn test_list_by_category() {
        let standard = list_by_category("standard");
        assert!(standard.iter().any(|e| e.code == 0));
        assert!(standard.iter().any(|e| e.code == 1));
        assert!(list_by_category("nonexistent").is_empty());
    }

    #[test]
    fn test_constants_and_helpers() {
        assert_eq!(EXIT_SUCCESS, 0);
        assert_eq!(EXIT_FAILURE, 1);
        assert_eq!(EXIT_USAGE, 64);
        assert_eq!(EXIT_TIMEOUT, 124);
        assert_eq!(EXIT_SIGNAL_INT, 130);
        assert_eq!(EXIT_SIGNAL_TERM, 143);
        assert!(is_success(0));
        assert!(!is_success(1));
        assert!(is_signal_exit(130));
        assert!(!is_signal_exit(1));
        assert_eq!(get_signal_from_exit(130), Some(2));
        assert_eq!(get_signal_from_exit(1), None);
    }

    #[test]
    fn test_bsd_directional_mappings_and_coincidences() {
        assert_eq!(map_bsd_to_fulmen(64).map(|m| m.code), Some(EXIT_USAGE));
        assert_eq!(
            map_bsd_to_fulmen(71).map(|m| m.code),
            Some(EXIT_RESOURCE_EXHAUSTED)
        );
        assert_eq!(map_bsd_to_fulmen(76), None);
        assert_eq!(map_fulmen_to_bsd(73).map(|m| m.code), Some(76));

        let cmp = compare_profile_code(70, ExitProfile::Fulmen, ExitProfile::BsdSysexits);
        assert!(!cmp.equivalent);
        assert_eq!(cmp.left_name, Some("EXIT_AUTHENTICATION_FAILED"));
        assert_eq!(cmp.right_name, Some("EX_SOFTWARE"));
    }

    #[test]
    fn test_list_exit_codes_non_empty() {
        assert!(!list_exit_codes().is_empty());
        assert!(!exit_categories().is_empty());
    }
}
