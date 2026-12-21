//! The pages of the docs that JSON errors point to.

/// The address of the English Markdown copy of a docs page.
macro_rules! page {
    ($path:literal) => {
        concat!("https://oss.zeabur.com/docs/zeatend/", $path, ".md")
    };
}

pub(crate) const INSTALL_WITH_COMMANDS: &str = page!("get-started/install-with-commands");
pub(crate) const ADD_NODES: &str = page!("operations/add-nodes");
pub(crate) const UNINSTALL: &str = page!("operations/uninstall");
pub(crate) const COMMANDS: &str = page!("reference/commands");

/// What `zeatend` alone prints when the install screens have no terminal.
pub(crate) const NO_TERMINAL: &str = concat!(
    "error: the install screens need a terminal. Install with commands instead: ",
    page!("get-started/install-with-commands")
);
