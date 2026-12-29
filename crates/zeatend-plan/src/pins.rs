//! What this zeatend release installs, pinned by digest.
//!
//! K3s and RKE2 releases carry no signatures or provenance; the only check upstream offers is a
//! `sha256sum-<arch>.txt` served from the same release page, which does not help when that page is
//! the thing tampered with. The digests are therefore copied into zeatend, and zeatend's own
//! signature is where trust starts. Another RKE2 version can still be chosen, but
//! the plan marks it unsupported and checks it only against the release's list.

/// An RKE2 release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rke2 {
    /// `v1.37.4+rke2r1`.
    pub version: &'static str,
    /// The Kubernetes minor it ships.
    pub kubernetes: &'static str,
    /// SHA-256 per architecture.
    pub amd64: Rke2Files,
    /// SHA-256 per architecture.
    pub arm64: Rke2Files,
}

/// The files of one architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rke2Files {
    /// `rke2.linux-<arch>.tar.gz`.
    pub tarball: &'static str,
    /// `rke2-images-core.linux-<arch>.tar.zst`.
    pub images_core: &'static str,
    /// `rke2-images-canal.linux-<arch>.tar.zst`.
    pub images_canal: &'static str,
}

/// The RKE2 release zeatend installs.
pub const RKE2: Rke2 = Rke2 {
    version: "v1.37.4+rke2r1",
    kubernetes: "1.37",
    amd64: Rke2Files {
        tarball: "8af15059d5073d958b6f235357a4e80833aa564b795c98a0912c515b22349d70",
        images_core: "20b21a92787bbaa32024aaf65554b3b2be5927839caf4591834670a382b096e7",
        images_canal: "afe9ffc7f9ecbaf48fbd4697a231fa406ba29e8ed241c97a685afe7d32a7cd77",
    },
    arm64: Rke2Files {
        tarball: "d8717cbe0b37c24c28de113558dd82613a632e766bab5637ed32e0884e41fd8d",
        images_core: "bfd5854d83aa3285dcaaac6eb8dcbd42114b45bd6814c32a3174336d6adb8947",
        images_canal: "a5f88f71553db7e9cafad3c559dff153a168fea2557ab1712329bbd2f2457587",
    },
};

impl Rke2 {
    /// The pinned files of an architecture (`amd64`, `arm64`).
    #[must_use]
    pub fn files(&self, arch: &str) -> Option<Rke2Files> {
        match arch {
            "amd64" => Some(self.amd64),
            "arm64" => Some(self.arm64),
            _ => None,
        }
    }
}

/// The GitHub release URL of an RKE2 file.
#[must_use]
pub fn rke2_url(version: &str, file: &str) -> String {
    format!(
        "https://github.com/rancher/rke2/releases/download/{}/{file}",
        version.replace('+', "%2B")
    )
}

/// A K3s release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct K3s {
    /// `v1.37.4+k3s1`.
    pub version: &'static str,
    /// The Kubernetes minor it ships.
    pub kubernetes: &'static str,
    /// SHA-256 of the binary, `k3s` (amd64) or `k3s-arm64`.
    pub binary: ArchFiles,
    /// SHA-256 of `k3s-airgap-images-<arch>.tar.zst`.
    pub images: ArchFiles,
    /// SHA-256 of `install.sh` at the release tag. It writes the systemd unit and the uninstall
    /// script; zeatend gives it the checked binary.
    pub install_script: &'static str,
}

/// The K3s release zeatend installs.
pub const K3S: K3s = K3s {
    version: "v1.37.4+k3s1",
    kubernetes: "1.37",
    binary: ArchFiles {
        amd64: "ad6b0a993104a25431e33689048daa021c446e0dbe084da22ab3efe4cea65107",
        arm64: "01b36617b995c4f796072a711c52eb82631cb7340e0de07884b80ff6125118f0",
    },
    images: ArchFiles {
        amd64: "9bd1081c012605c23abab108706f6b6e6a21901018c7525ae189893dbfe7dc08",
        arm64: "4aa44e292d7f1cc3b55d9f1973dee4112302915a43f65c336ed9ae3ca021120a",
    },
    install_script: "ed01f89fd977bf20ac1516bbebf8370bf3ddbaa55dac8aba610956a4c78cc00b",
};

impl K3s {
    /// The binary's file name on the release page.
    #[must_use]
    pub fn binary_file(arch: &str) -> String {
        if arch == "amd64" {
            "k3s".to_owned()
        } else {
            format!("k3s-{arch}")
        }
    }
}

/// The GitHub release URL of a K3s file.
#[must_use]
pub fn k3s_url(version: &str, file: &str) -> String {
    format!(
        "https://github.com/k3s-io/k3s/releases/download/{}/{file}",
        version.replace('+', "%2B")
    )
}

/// The URL of K3s's `install.sh` at a release tag.
#[must_use]
pub fn k3s_install_script_url(version: &str) -> String {
    format!(
        "https://raw.githubusercontent.com/k3s-io/k3s/{}/install.sh",
        version.replace('+', "%2B")
    )
}

/// A file of one architecture and its SHA-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchFiles {
    /// SHA-256 of the amd64 file.
    pub amd64: &'static str,
    /// SHA-256 of the arm64 file.
    pub arm64: &'static str,
}

impl ArchFiles {
    /// The SHA-256 of an architecture (`amd64`, `arm64`).
    #[must_use]
    pub const fn get(&self, arch: &str) -> Option<&'static str> {
        match arch.as_bytes() {
            b"amd64" => Some(self.amd64),
            b"arm64" => Some(self.arm64),
            _ => None,
        }
    }
}
