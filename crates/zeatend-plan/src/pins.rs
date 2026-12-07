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
    /// `v1.37.3+rke2r1`.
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

/// The RKE2 release zeatend installs, published 2026-12-02. It ships runc v1.4.4, which fixes
/// CVE-2026-119101, so it skips the seven-day minimum release age.
pub const RKE2: Rke2 = Rke2 {
    version: "v1.37.3+rke2r1",
    kubernetes: "1.37",
    amd64: Rke2Files {
        tarball: "500f3c7721f56b9a7765de6936995138e230022b94dee3b52fd2bec5eaa4eb51",
        images_core: "2b2341ceb775d03161408b5ffea86692f2415e25f7cfcf5d2181071edf8c357f",
        images_canal: "bb5488c13ee3cda3ce5161a6da36ac6c4935293d0ed79c215700c73c6a149fc9",
    },
    arm64: Rke2Files {
        tarball: "35d46007bdcffe84a8ecfacce02cf15a133e91a594951168065c248fbe7ed460",
        images_core: "e329677eb9ec51e15d2d959f44b6ce1d2f2a6fe89af0e95953383e513cd86218",
        images_canal: "322e131be055d81721a61b515fda44aa55804b4fbd24de0858119c9f05d7e730",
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
    /// `v1.37.3+k3s1`.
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

/// The K3s release zeatend installs, published 2026-12-02: the Kubernetes release of
/// [`RKE2`].
pub const K3S: K3s = K3s {
    version: "v1.37.3+k3s1",
    kubernetes: "1.37",
    binary: ArchFiles {
        amd64: "08ff1663d3e1aa392785c3d8928a33b296ccb6753037e00b490ce35a9810ec3c",
        arm64: "7bbdc4f00188922273a26ab6309a9faa5ae197bd9665a2c30f9449a51693af84",
    },
    images: ArchFiles {
        amd64: "0dc2fb9892e27f19c72ef640310afa20ee418b653a0049b44dce21bafbd8a308",
        arm64: "d1f97e2557ce29a9a0260482549068d1e07e5bb9c3061bca8e72b38174087f84",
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

/// A file of a GitHub release and its SHA-256.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// The file name.
    pub file: String,
    /// The download URL.
    pub url: String,
    /// The expected SHA-256.
    pub sha256: &'static str,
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

/// A `KubeSolo` release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KubeSolo {
    /// `v1.3.2`.
    pub version: &'static str,
    /// The Kubernetes minor it ships.
    pub kubernetes: &'static str,
    /// The offline archive, which carries the images `KubeSolo` runs (pause, `CoreDNS`,
    /// local-path-provisioner). The online one pulls them by tag.
    pub offline: ArchFiles,
}

/// The `KubeSolo` release zeatend installs, published 2026-12-07. It fixes CVEs in the v1.3.1
/// image, so it skips the seven-day minimum release age.
///
/// It ships Kubernetes 1.36.6: `KubeSolo` has no 1.37 release yet, so a `KubeSolo` host runs one
/// minor behind K3s and RKE2. Upstream publishes checksums only on the release page, so the
/// digests are copied here as for RKE2.
pub const KUBESOLO: KubeSolo = KubeSolo {
    version: "v1.3.2",
    kubernetes: "1.36",
    offline: ArchFiles {
        amd64: "dd36ff642af6228a1d98c839da97cf9a93399e187c2cc25559fe8e258f65904e",
        arm64: "5888f0e53a280a9b4ec50b2db32ff74203c22da33a34fe36466b3b8a0252a9a6",
    },
};

impl KubeSolo {
    /// The offline archive of an architecture.
    #[must_use]
    pub fn archive(&self, arch: &str) -> Option<Asset> {
        let sha256 = self.offline.get(arch)?;
        let file = format!("kubesolo-{}-linux-{arch}-offline.tar.gz", self.version);
        Some(Asset {
            url: format!(
                "https://github.com/portainer/kubesolo/releases/download/{}/{file}",
                self.version
            ),
            file,
            sha256,
        })
    }
}

/// kubectl of the Kubernetes release `KubeSolo` ships; `KubeSolo` has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kubectl {
    /// `v1.36.6`.
    pub version: &'static str,
    /// SHA-256 of the binary.
    pub binary: ArchFiles,
}

/// The kubectl zeatend uses with `KubeSolo`.
pub const KUBECTL: Kubectl = Kubectl {
    version: "v1.36.6",
    binary: ArchFiles {
        amd64: "29818b6729dc9262b692307470d0558d027725e738be5dd47c760261868a2634",
        arm64: "35507ef408c3d38849e5d3203e18f8e861db822aa664101a9ced0869edd06046",
    },
};

impl Kubectl {
    /// The binary of an architecture.
    #[must_use]
    pub fn binary(&self, arch: &str) -> Option<Asset> {
        let sha256 = self.binary.get(arch)?;
        Some(Asset {
            url: format!(
                "https://dl.k8s.io/release/{}/bin/linux/{arch}/kubectl",
                self.version
            ),
            file: "kubectl".to_owned(),
            sha256,
        })
    }
}
