//! Whether a downloaded app was signed by the same key as the running one.

use std::path::Path;

use core_foundation::base::TCFType;
use core_foundation::url::CFURL;
use security_framework::os::macos::code_signing::{Flags, SecCode, SecRequirement, SecStaticCode};

unsafe extern "C" {
    fn SecCodeCopyDesignatedRequirement(
        code: *const std::ffi::c_void,
        flags: u32,
        requirement: *mut <SecRequirement as TCFType>::Ref,
    ) -> i32;
}

/// The running app's designated requirement: its identifier and the leaf certificate it was
/// signed with, as macOS checks them for the app's privacy grants.
pub fn own_requirement() -> Result<SecRequirement, String> {
    let code = SecCode::for_self(Flags::NONE).map_err(|e| e.to_string())?;
    let mut requirement = std::ptr::null_mut();
    // SAFETY: a SecCodeRef may stand in for a SecStaticCodeRef here; the call returns a +1 reference.
    let status = unsafe { SecCodeCopyDesignatedRequirement(code.as_CFTypeRef(), 0, &mut requirement) };
    if status != 0 || requirement.is_null() {
        return Err(format!("no designated requirement ({status})"));
    }
    // SAFETY: `requirement` was just created for us (create rule).
    Ok(unsafe { SecRequirement::wrap_under_create_rule(requirement) })
}

/// Checks the whole bundle, every architecture, nested code and resources, and refuses symlinks
/// that point out of it.
pub fn satisfies(bundle: &Path, requirement: &SecRequirement) -> Result<(), String> {
    let url = CFURL::from_path(bundle, true).ok_or("not a path")?;
    let code = SecStaticCode::from_path(&url, Flags::NONE).map_err(|e| e.to_string())?;
    let flags = Flags::STRICT_VALIDATE | Flags::CHECK_ALL_ARCHITECTURES | Flags::CHECK_NESTED_CODE | Flags::RESTRICT_SYMLINKS;
    code.check_validity(flags, requirement).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_identifier_or_signer_is_refused() {
        let ours: SecRequirement = "identifier \"local.ytmusic-tray\"".parse().unwrap();
        let calculator = Path::new("/System/Applications/Calculator.app");
        assert!(satisfies(calculator, &ours).is_err());
        let apple: SecRequirement = "anchor apple".parse().unwrap();
        assert!(satisfies(calculator, &apple).is_ok());
        assert!(satisfies(Path::new("/nonexistent/X.app"), &apple).is_err());
    }

    #[test]
    fn the_test_binary_has_a_requirement_no_system_app_meets() {
        let own = own_requirement().unwrap();
        assert!(satisfies(Path::new("/System/Applications/Calculator.app"), &own).is_err());
    }
}
