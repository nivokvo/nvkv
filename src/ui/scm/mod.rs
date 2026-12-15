// nvkv: modified from upstream tty7 (Apache-2.0). See NOTICE and docs/CHANGES-FROM-TTY7.md.
//! Source control: the panel, its file rows, and the commit box.
//!
//! Every file here hangs `impl Tty7App` blocks, the same shape `sftp.rs` and
//! `file_tree.rs` use. The directory only keeps the surface from piling into
//! `right_panel.rs`.

// What is left allowed is `status_rank`, which is the file tree's to use.
pub(crate) mod actions;
pub(crate) mod panel;
pub(crate) mod path;
pub(crate) mod state;
#[allow(dead_code)]
pub(crate) mod status;
pub(crate) mod tree;

pub(crate) use actions::ScmIntent;
pub(crate) use state::ScmPanelState;
