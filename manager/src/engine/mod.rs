pub mod cuda;
pub mod install;
pub mod lifeline;
pub mod manifest;
pub mod releases;
pub mod source;
pub mod switch;
pub mod versions;

/// A detached desktop Manager must not open a console for the engine or its helpers.
/// Keep the usual stdin/stdout/stderr handling so logs and diagnostic output still work.
pub(crate) fn command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let mut cmd = tokio::process::Command::new(program);
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        cmd
    }
    #[cfg(not(windows))]
    tokio::process::Command::new(program)
}
