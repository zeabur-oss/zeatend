//! Traditional Chinese, as written in Taiwan.

use zeatend_plan::cluster::{Distribution, PortUse};
use zeatend_plan::finding::{Finding, Status, Topic, etcd_quorum};
use zeatend_plan::longhorn::{MODULES_FILE, MULTIPATH_FILE, Need};
use zeatend_plan::precondition::Stale;
use zeatend_plan::record::ZEATEND_VERSION;
use zeatend_plan::size::{to_gib, to_mib};
use zeatend_plan::steps::Step;

use super::{Joined, Key, Messages, Ready, Screen, Screens, gib, zh_list};

pub(super) const MESSAGES: Messages = Messages {
    checking_host: "正在檢查主機",
    apply_stops: "apply 會在這些檢查停止，請先修正失敗的項目。",
    host_not_ready: "主機尚未就緒，請修正失敗的項目，再執行一次 apply",
    not_plan: |path, reason| {
        format!(
            "未變更任何內容：{path} 不是此版本 zeatend 產生的計畫（{reason}）。請重新執行 \
             `zeatend plan --output json`，並檢查新的計畫"
        )
    },
    stale,
    doctor_needs_root: "doctor 需要讀取叢集的檔案和憑證，請以 root 身分執行（加上 sudo）",
    no_config_installer,
    no_config_defaults,
    following_unit,
    started_unit,
    telemetry_on: "zeatend 會傳送版本、發行版和安裝是否成功，協助改善 Zeatend。加上 \
                   --no-telemetry 或設定 DO_NOT_TRACK=1 即可關閉。傳送的內容見：\
                   https://oss.zeabur.com/zh-TW/docs/zeatend/reference/telemetry/",
    starting_unit,
    restarting_unit,
    waiting_for_node,
    restarting_canal,
    step,
    done: DONE,
    ready,
    joined,
    status,
    topic,
    finding,
    screens: &SCREENS,
};

const SCREENS: Screens = Screens {
    screen: |screen| match screen {
        Screen::Server => "伺服器",
        Screen::Access => "連線方式",
        Screen::Review => "確認",
        Screen::Install => "安裝",
    },
    key: |key| match key {
        Key::Choose => "選擇",
        Key::Next => "繼續",
        Key::Back => "上一步",
        Key::Field => "下一欄",
        Key::Language => "語言",
        Key::Quit => "結束",
        Key::Install => "開始安裝",
        Key::Leave => "關閉畫面，安裝會繼續",
        Key::Close => "關閉",
    },

    server_title: "伺服器資訊",
    host_name: "主機名稱",
    system: "系統",
    cpu: "CPU",
    memory: "記憶體",
    addresses: "位址",
    cpus: |n| format!("{n} 個核心"),
    private_address: |address| format!("{address}（內網）"),
    no_address: "無",
    distribution_title: "選擇要安裝的 Kubernetes",
    distribution_about: |distribution| match distribution {
        Distribution::KubeSolo => "單一節點，占用資源最少，無法加入工作節點。",
        Distribution::K3s => "輕量，比照 RKE2 的 CIS 設定強化安全性，之後可加入工作節點。",
        Distribution::Rke2 => "採用 RKE2 的 CIS 設定，適合由三台伺服器組成的控制平面。",
    },
    checks_title: "主機檢查",
    checks_summary: |failed, warned| match (failed, warned) {
        (0, 0) => "全部通過".to_owned(),
        (0, w) => format!("{w} 項警告"),
        (f, 0) => format!("{f} 項失敗"),
        (f, w) => format!("{f} 項失敗，{w} 項警告"),
    },
    checks_stop: "修正失敗的項目後，再執行一次 sudo zeatend。",

    access_title: "你的電腦如何連線到叢集",
    access_private: "此伺服器只有內網位址。你的電腦要用哪個位址連線？",
    access_public: "你的電腦會用此位址連線到 API 伺服器。如果要用其他位址，請在下方修改。",
    field_address: "位址",
    field_address_hint: "API 伺服器的憑證會包含此位址，kubectl 才能連線。",
    field_name: "DNS 名稱（選填）",
    field_name_hint: "指向此伺服器的名稱，也會加入憑證。",
    field_node: "節點名稱（選填）",
    field_node_hint: |name| format!("留空時，節點名稱為 {name}。"),
    bad_address: "請輸入 IP 位址，例如 203.0.113.7。",
    bad_name: "請輸入 DNS 名稱，例如 k8s.example.com。",
    bad_node: "請使用小寫英文字母、數字、連字號（-）和句點（.），並以字母或數字開頭和結尾。",

    review_title: "安裝前確認",
    review_release: "Kubernetes",
    review_address: "位址",
    review_name: "DNS 名稱",
    review_no_name: "未填寫，kubectl 會用位址連線",
    review_node: "節點名稱",
    review_config: "設定檔",
    review_next: "接下來的步驟",
    next_write: |path| format!("zeatend 會將這些選擇寫入 {path}。"),
    next_update: |path| format!("zeatend 會將這些選擇儲存至 {path}，其他設定保持不變。"),
    next_unit: "安裝會在 systemd 單元中執行，SSH 連線中斷也會繼續。",
    next_follow: "再次執行 sudo zeatend 即可查看進度。",
    next_telemetry: "安裝時會傳送版本、發行版和安裝是否成功，協助改善 Zeatend。若要關閉，\
                     請先結束，再執行 sudo zeatend --no-telemetry。",

    install_title: "正在安裝",
    install_unit: |unit| format!("在 {unit} 中執行"),
    install_elapsed: |time| format!("已經過 {time}"),
    install_starting: "正在準備安裝",
    install_done: "叢集已就緒。",
    install_failed: "安裝失敗。",
    duration: |minutes, seconds| {
        if minutes == 0 {
            format!("{seconds} 秒")
        } else {
            format!("{minutes} 分 {seconds} 秒")
        }
    },
    log_title: "紀錄",
    result_title: "接下來",
    result_more: "按 Enter 關閉畫面後，終端機會印出完整內容。",

    language_title: "語言",
    language_hint: "選取後立即切換。",
    language_needs_utf8: "終端機需支援 UTF-8",

    reading_host: "正在讀取主機資訊",
    left: |unit| format!("安裝會在 {unit} 中繼續。執行 `sudo zeatend` 即可再次查看進度。"),
    needs_root: "請以 root 身分執行 zeatend：sudo zeatend",
    needs_systemd: "此主機未使用 systemd，無法開啟畫面。請先編寫 /etc/zeatend/config.yaml，\
                    再執行 sudo zeatend apply --foreground",
    joins: |path| format!("{path} 會將此主機加入叢集，請執行 sudo zeatend apply"),
};

const DONE: &str = "完成";

fn no_config_installer(config: &str, installer: &str) -> String {
    format!("找不到設定檔 {config}，改用 zeabur-installer 寫入 {installer} 的發行版和主機設定。")
}

fn no_config_defaults(config: &str) -> String {
    format!("找不到設定檔 {config}，改用預設值：在此主機上安裝 K3s。")
}

fn following_unit(unit: &str) -> String {
    format!("{unit} 正在執行安裝，以下顯示安裝進度。")
}

fn started_unit(unit: &str) -> String {
    format!("安裝在 {unit} 中執行。此工作階段結束後，執行 `sudo zeatend apply` 即可再次查看進度。")
}

fn starting_unit(unit: &str) -> String {
    format!("正在啟動 {unit}，首次啟動需要幾分鐘")
}

fn restarting_unit(unit: &str) -> String {
    format!("正在重新啟動 {unit} 以套用新的設定")
}

fn restarting_canal(iface: &str) -> String {
    let iface = if iface.is_empty() {
        "預設路由"
    } else {
        iface
    };
    format!("正在依序重新啟動各節點的 Canal，改用 {iface}")
}

fn waiting_for_node(node: &str) -> String {
    format!("節點 {node}")
}

const fn step(step: Step) -> &'static str {
    match step {
        Step::CheckHost => "正在檢查主機",
        Step::PrepareLonghorn => "正在為 Longhorn 準備此節點",
        Step::Download => "正在下載發行版",
        Step::WriteFiles => "正在寫入設定檔",
        Step::PrepareHost => "正在準備主機",
        Step::InstallRelease => "正在安裝發行版",
        Step::StartService => "正在啟動服務",
        Step::WaitReady => "正在等待節點就緒",
        Step::WaitRemoved => "正在等待已停用的元件移除完畢",
        Step::ProtectCertificates => "正在將憑證設為僅限 root 讀取",
        Step::WaitAddons => "正在等待 CoreDNS 和 local-path 儲存空間啟動",
        Step::WriteRecord => "正在寫入安裝紀錄",
        Step::WriteKubeconfig => "正在寫入 kubeconfig",
    }
}

fn ready(r: &Ready<'_>) -> String {
    let host = r.host.unwrap_or("<伺服器位址>");
    let node = r.node;
    let sed = r.rewrite.map_or_else(String::new, |(from, to)| {
        format!("  sed -i.bak 's#{from}#{to}#' ~/.kube/{node}.yaml\n")
    });
    let mut text = format!(
        "{} 已在 {node} 上執行。\n\n在此伺服器上列出節點：\n  {} get nodes -o wide\n\n\
         在你的電腦上使用此叢集：\n  \
         mkdir -p ~/.kube\n  (umask 077; ssh <使用者>@{host} sudo cat {} > ~/.kube/{node}.yaml)\n{sed}  KUBECONFIG=~/.kube/{node}.yaml kubectl get nodes\n\n\
         持有此檔案的人即擁有叢集管理員權限，請像 SSH 金鑰一樣妥善保管。",
        r.cluster, r.kubectl, r.kubeconfig
    );
    if r.rewrite.is_none() {
        text.push_str(
            "如果你的電腦要用其他位址連線到伺服器，請修改檔案中的 `server:`，並將該位址加入 \
             host.tlsSan。",
        );
    }
    if r.add_nodes {
        text.push_str(
            "\n\n若要加入節點，請在此伺服器上執行 `sudo zeatend node add`，執行後會列出要在新主機上執行的指令。",
        );
    }
    text
}

fn joined(j: &Joined<'_>) -> String {
    let role = if j.server {
        "伺服器"
    } else {
        "工作節點"
    };
    format!(
        "{} 已以{role}身分加入叢集。在伺服器上列出節點：\n  {} get nodes -o wide",
        j.node, j.kubectl
    )
}

fn stale(stale: &Stale) -> String {
    let why = match stale {
        Stale::Writes => {
            "設定檔、此主機或 zeatend 已變更，現在執行 apply 的操作與檔案中的計畫不同".to_owned()
        }
        Stale::File(path) => format!("產生計畫後，{path} 已有變更"),
        Stale::Release { reviewed, now } => format!(
            "產生計畫時已安裝的版本為 {}，現在為 {}",
            reviewed.as_deref().unwrap_or("（無）"),
            now.as_deref().unwrap_or("（無）")
        ),
        Stale::Record => "產生計畫後，安裝紀錄已有變更".to_owned(),
    };
    format!(
        "未變更任何內容：{why}。請重新執行 `zeatend plan --output json`，檢查新的計畫後再套用。"
    )
}

const fn status(status: Status) -> &'static str {
    match status {
        Status::Pass => "通過",
        Status::Warn => "警告",
        Status::Fail => "失敗",
    }
}

const fn topic(topic: Topic) -> &'static str {
    match topic {
        Topic::Root => "root 權限",
        Topic::Systemd => "systemd",
        Topic::Time => "時鐘",
        Topic::Swap => "置換空間",
        Topic::CrashKernel => "kdump 記憶體",
        Topic::OtherKubernetes => "其他 Kubernetes",
        Topic::Ports => "連接埠",
        Topic::DiskSpace => "磁碟空間",
        Topic::DiskEncryption => "磁碟加密",
        Topic::Docker => "Docker",
        Topic::Service => "服務",
        Topic::Api => "Kubernetes API",
        Topic::InstallRecord => "安裝紀錄",
        Topic::Nodes => "節點",
        Topic::KubeletReserves => "kubelet 保留資源",
        Topic::SecretsEncryption => "Secret 加密",
        Topic::Gomemlimit => "GOMEMLIMIT",
        Topic::Storage => "儲存",
        Topic::Downloads => "下載",
        Topic::Mirrors => "鏡像站",
        Topic::NodeName => "節點名稱",
        Topic::NetworkInterface => "網路介面",
        Topic::Iptables => "iptables",
        Topic::Localhost => "localhost",
        Topic::DnsSearch => "DNS 搜尋網域",
        // Plan findings stay in English until zeatend#32 words them.
        Topic::Memory
        | Topic::Release
        | Topic::Server
        | Topic::Firewall
        | Topic::HighAvailability
        | Topic::JoinToken => super::en::topic(topic),
    }
}

/// Something a node lacks for Longhorn.
fn need(need: &Need) -> String {
    match need {
        Need::Package { program, apt, dnf } => format!("{program}（套件 {apt}，RHEL 上是 {dnf}）"),
        Need::ModulesFile => format!("開機時載入模組的 {MODULES_FILE}"),
        Need::Module { module } => format!("{module} 模組"),
        Need::Iscsid => "已啟用且正在執行的 iscsid".to_owned(),
        Need::MultipathBlacklist => format!("讓 multipathd 避開 Longhorn 磁碟的 {MULTIPATH_FILE}"),
    }
}

fn and_list(items: &[String]) -> String {
    zh_list(items, "和")
}

#[expect(
    clippy::too_many_lines,
    reason = "one arm for each finding, so a finding without words does not compile"
)]
fn finding(finding: &Finding) -> String {
    match finding {
        Finding::RootOk => "以 root 身分執行".to_owned(),
        Finding::RootNo => "請以 root 身分執行 apply（加上 sudo）".to_owned(),
        Finding::SystemdOk => "init 系統是 systemd".to_owned(),
        Finding::SystemdNo => {
            "Kubernetes 以 systemd 服務執行，但此主機未使用 systemd".to_owned()
        }
        Finding::TimeOk => "時鐘已同步".to_owned(),
        Finding::TimeDrift => "時鐘未同步，時間偏移會使憑證和權杖失效（執行 \
                               timedatectl set-ntp true）"
            .to_owned(),
        Finding::TimeUnknown => "無法向 timedatectl 確認時鐘是否同步".to_owned(),
        Finding::SwapOff => "置換空間已關閉".to_owned(),
        Finding::SwapOn => "置換空間已開啟，kubelet 要求關閉（執行 swapoff -a，並從 /etc/fstab \
                            移除置換空間的設定）"
            .to_owned(),
        Finding::SwapUnknown => "無法讀取 /proc/swaps".to_owned(),
        Finding::CrashNone => "核心沒有為 kdump 保留記憶體".to_owned(),
        Finding::CrashKept { kept_bytes } => format!(
            "核心為 kdump 保留了 {mib} MiB 記憶體，執行 sudo apt purge kdump-tools && sudo \
             update-grub 後重新開機即可釋放", mib = to_mib(*kept_bytes)),
        Finding::OthersNone => "沒有找到".to_owned(),
        Finding::OthersFound { found } => {
            let named: Vec<String> = found
                .iter()
                .map(|l| format!("{} 的 {}", l.distribution, l.path))
                .collect();
            format!("找到 {}，如果仍在執行，請先解除安裝", and_list(&named))
        }
        Finding::PortsFree { ports } => {
            let numbers: Vec<String> = ports.iter().map(u16::to_string).collect();
            format!("{} 都沒有程式使用", and_list(&numbers))
        }
        Finding::PortsBusy { ports } => {
            let named: Vec<String> = ports
                .iter()
                .map(|p| format!("{}（{}）", p.port, port_use(p.purpose)))
                .collect();
            format!(
                "已有程式使用 {}，執行 `ss -ltnp` 可查看占用各連接埠的程式",
                named.join("、")
            )
        }
        Finding::DiskUnknown { path } => format!("無法讀取 {path} 的可用空間"),
        Finding::DiskLow {
            free_bytes,
            path,
            needed_bytes,
        } => format!(
            "{path} 只剩 {} GiB 可用空間，叢集的映像檔和資料至少需要 {needed_gib} GiB",
            gib(*free_bytes), needed_gib = to_gib(*needed_bytes)),
        Finding::DiskTight {
            free_bytes,
            path,
            roomy_bytes,
        } => format!(
            "{path} 有 {} GiB 可用空間，建議保留 {roomy_gib} GiB 以上給映像檔、日誌和磁碟區",
            gib(*free_bytes), roomy_gib = to_gib(*roomy_bytes)),
        Finding::DiskOk {
            free_bytes,
            path,
        } => format!("{path} 有 {} GiB 可用空間", gib(*free_bytes)),
        Finding::CryptYes { paths } => {
            let named: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
            let all = if paths.len() == 1 { "" } else { "都" };
            format!("{} {all}在 dm-crypt 裝置上", and_list(&named))
        }
        Finding::CryptRequiredPlain { path } => {
            format!("設定了 host.requireEncryptedDisk，但 {path} 不在加密裝置上")
        }
        Finding::CryptRequiredUnknown { path } => {
            format!("設定了 host.requireEncryptedDisk，但無法判斷 {path} 是否加密")
        }
        Finding::CryptNo { path } => format!(
            "{path} 不在加密磁碟上，磁碟區和資料庫都會以未加密的形式儲存。大多數 VPS \
             方案無法事後加密磁碟，若要存放敏感資料，請選擇供應商會加密磁碟的方案。"
        ),
        Finding::CryptUnknown { path } => format!("無法判斷 {path} 是否加密"),
        Finding::DockerNone => "沒有 Docker，iptables 的 FORWARD 原則也不是 DROP".to_owned(),
        Finding::DockerFound { found } => format!(
            "此主機上有 Docker（{}）。Docker 會將 iptables 的 FORWARD 原則設為 DROP，導致 Pod \
             無法連上網際網路。請先停止並移除 Docker。",
            found.join("、")
        ),
        Finding::ForwardDrop => "iptables 的 FORWARD 原則是 DROP，Pod 無法連上網際網路。請找出設定此\
                                 原則的程式（例如 Docker、ufw）並修改。"
            .to_owned(),
        Finding::InterfaceOk {
            interface,
            addresses,
        } => format!("節點以 {interface} 上的 {} 註冊", and_list(addresses)),
        Finding::InterfaceMissing { interface } => format!(
            "此主機沒有 {interface} 介面。請將 network.interface 設為 `ip link` 列出的介面。"
        ),
        Finding::InterfaceNoAddress { interface } => format!(
            "{interface} 沒有節點可以註冊的位址：沒有 IPv4 位址，也沒有非暫時的 IPv6 位址。\
             請為此介面設定位址，或將 network.interface 設為其他介面。"
        ),
        Finding::InterfaceTailscale { interface, address } => format!(
            "{interface} 是 Tailscale 的介面：{address} 在 100.64.0.0/10 之內。Tailscale 會把 \
             flannel 的流量送回自己的通道。請移除 network.interface，改用 K3s 的 Tailscale 整合，\
             做法見 https://oss.zeabur.com/zh-TW/docs/zeatend/operations/private-network/ 。"
        ),
        Finding::IptablesOk => "iptables-save 可讀取主機的規則".to_owned(),
        Finding::IptablesUnreadable { command, error } => format!(
            "{command} 執行失敗（{error}），Calico 和 kube-proxy 無法讀取規則，也就無法啟動。\
             可能有其他程式寫入了 iptables 無法解析的 nftables 規則。如果是 Tailscale，請改用 \
             iptables 模式，做法見 https://oss.zeabur.com/zh-TW/docs/zeatend/operations/private-network/ 。"
        ),
        Finding::LocalhostOk => "/etc/hosts 將 localhost 指向 ::1".to_owned(),
        Finding::LocalhostIpv4 => "/etc/hosts 未將 localhost 指向 ::1。節點只有 IPv6 位址時，\
                                   RKE2 的控制平面和 kube-proxy 只會監聽 ::1，連線到 localhost \
                                   的健康檢查會失敗。請在 ::1 那一行加上 localhost：\
                                   `::1 localhost ip6-localhost ip6-loopback`。"
            .to_owned(),
        Finding::DnsSearchOk { domains } => {
            format!("查詢 {} 底下的虛構名稱時得到 NXDOMAIN", and_list(domains))
        }
        Finding::DnsSearchExists { domains } => {
            let domains = and_list(domains);
            format!(
                "查詢 {domains} 底下的虛構名稱時沒有得到 NXDOMAIN，彷彿名稱存在。Pod \
                 會先在名稱後面加上各個搜尋網域查詢，而 musl 的解析器拿到這個回應就會停止，\
                 所以 Alpine 映像檔裡的程式和 Zeabur Builder 會找不到 api.github.com \
                 這類名稱。請從主機的 DNS 設定移除 {domains}，也就是 /etc/resolv.conf 的 \
                 search 那一行，或寫入這一行的設定。"
            )
        }
        Finding::DnsSearchUnknown { domain, reason } => {
            format!("無法向 DNS 查詢 {domain} 底下的虛構名稱（{reason}）")
        }
        Finding::WorkerVerified { worker, peer } => format!("{worker} 已就緒且可排程。{worker} 和 {peer} 上的 Pod 可雙向連線。已刪除測試命名空間。"),
        Finding::WorkerFailed { worker, reason } => format!("無法驗證 {worker}：{reason}"),
        Finding::WorkerCapacity { cpu_millis, memory_bytes } => format!("自 node add 以來，叢集可分配的 CPU 變化為 {cpu_millis:+}m，記憶體變化為 {}。", super::memory_change(*memory_bytes)),
        Finding::WorkerCapacityUnknown => "無法比較容量。請在新增下一個節點前，回到產生加入設定的伺服器執行。".to_owned(),
        Finding::NotInstalled => {
            "此主機未安裝 K3s、RKE2 或 KubeSolo，請用 `sudo zeatend apply` 安裝".to_owned()
        }
        Finding::DownloadsOk { url } => format!("{url} 可以連線"),
        Finding::DownloadsNo { url, reason } => format!(
            "無法連線到 {url}（{reason}），請依照 \
             https://oss.zeabur.com/zh-TW/docs/zeatend/get-started/without-github/ 在設定檔中設定 proxy.https 代理伺服器"
        ),
        Finding::MirrorOk { endpoint } => format!("鏡像站 {endpoint} 可以連線"),
        Finding::MirrorNo { endpoint, reason } => format!(
            "無法連線到鏡像站 {endpoint}（{reason}），映像檔會改從下一個鏡像站或映像檔倉庫本身下載"
        ),
        Finding::ServiceEnvironmentReplaced { path } => format!("K3s 安裝程式會覆寫 {path}。套用前，請將 etcd 快照憑證等設定移至獨立檔案，再透過 systemd drop-in 的 EnvironmentFile 載入。"),
        Finding::ServiceRunning { unit } => format!("{unit} 正在執行"),
        Finding::ServiceDisabled { unit } => format!("{unit} 未設定為開機時自動啟動。請執行 sudo systemctl enable {unit}。"),
        Finding::ServiceStopped { unit } => format!(
            "{unit} 未執行，請用 `sudo journalctl -u {unit} -n 100` 查看原因，再用 `sudo \
             systemctl restart {unit}` 重新啟動"
        ),
        Finding::ApiReady => "API 伺服器有回應 /readyz".to_owned(),
        Finding::ApiDown { unit } => format!(
            "API 伺服器 30 秒內沒有回應 /readyz，用 `sudo journalctl -u {unit} -n 100` 查看原因"
        ),
        Finding::RecordOk { writer } => format!("安裝紀錄由 {writer} 寫入"),
        Finding::RecordMissing { path } => format!(
            "{path} 沒有安裝紀錄：此節點不是由 zeatend 安裝，或 apply 未執行完畢。請執行 `sudo \
             zeatend apply`。"
        ),
        Finding::RecordNewer { zeatend_version } => format!(
            "安裝紀錄由 zeatend {zeatend_version} 寫入，目前執行的是 zeatend {ZEATEND_VERSION}。請改用 \
             zeatend {zeatend_version} 或更新的版本。"
        ),
        Finding::NodesReady { names } => format!("{} {}已就緒", and_list(names), all(names)),
        Finding::NodesNotReady { names, command } => {
            format!("{} 尚未就緒，用 `{command}` 查看原因", and_list(names))
        }
        Finding::NodesNone { unit } => format!(
            "叢集沒有任何節點，請用 `sudo journalctl -u {unit} -n 100` 查看 kubelet 未註冊的原因"
        ),
        Finding::EtcdReady { members } => {
            let spare = members.len() - etcd_quorum(members.len());
            format!("etcd 在 {} 上執行，{}已就緒，其中 {spare} 台停機時控制平面仍會運作", and_list(members), all(members))
        }
        Finding::EtcdTwo { members } => format!("etcd 只在 {} 兩台 server 上執行，任何一台停機，控制平面就會停止運作。請用 `zeatend node add --role server` 加入第三台 server。", and_list(members)),
        Finding::EtcdDown { down, members } => {
            format!("{} 尚未就緒。etcd 的 {members} 個成員中至少要有 {} 個在執行，少於此數目時控制平面就會停止運作", and_list(down), etcd_quorum(*members))
        }
        Finding::NodesUnknown { reason } => format!("無法讀取節點：{reason}"),
        Finding::ReservesSet { names } => format!(
            "{} 的 kubelet {}替系統保留了足夠的記憶體",
            and_list(names),
            all(names)
        ),
        Finding::ReservesLow {
            nodes,
            needed_bytes,
            distribution,
        } => {
            let kept: Vec<String> = nodes
                .iter()
                .map(|k| format!("{} 只有 {} MiB", k.name, to_mib(k.kept_bytes)))
                .collect();
            format!(
                "Pod 無法使用的記憶體：{}，少於系統閒置時需要的 {} MiB，Pod \
                 可能占用系統和 kubelet 需要的記憶體（未設定 system-reserved 或 \
                 kube-reserved）。{}。",
                kept.join("、"),
                to_mib(*needed_bytes),
                reserves_fix(*distribution)
            )
        }
        Finding::ReservesUnknown { name } => {
            format!("節點 {name} 沒有回報記憶體容量或可分配的記憶體")
        }
        Finding::GomemlimitOk { memory } => format!(
            "k3s server 的 heap 目標是 {} MiB，至少是存活 heap {} MiB 的兩倍，GOMEMLIMIT 為 {} MiB",
            to_mib(memory.goal_bytes), to_mib(memory.live_bytes), to_mib(memory.limit_bytes)
        ),
        Finding::GomemlimitBinding { memory, suggested } => format!(
            "GOMEMLIMIT 限制了 heap 的成長：k3s server 的存活 heap 是 {} MiB，heap 目標大小為 {} \
             MiB，上限為 {} MiB{}，導致垃圾回收更頻繁。請在設定檔中設定 `{}`，取代原有的 \
             `memory` 設定，再執行 `sudo zeatend apply`，K3s 會重新啟動",
            to_mib(memory.live_bytes),
            to_mib(memory.goal_bytes),
            to_mib(memory.limit_bytes),
            if memory.limiter_cycle > 0 {
                format!("，GC CPU 限制器也在第 {} 次回收時開啟過", memory.limiter_cycle)
            } else {
                String::new()
            },
            super::en::preset_yaml(*suggested)
        ),
        Finding::GomemlimitUnknown { reason } => {
            format!("無法讀取 k3s server 的指標：{reason}")
        }
        Finding::SecretsEncrypted { provider } => {
            format!("API 伺服器以加密形式儲存 Secret（{provider}）")
        }
        Finding::SecretsPlain { distribution } => format!(
            "API 伺服器以未加密形式儲存 Secret，用 `sudo {} secrets-encrypt status` 查看狀態",
            distribution.distribution().id()
        ),
        Finding::LonghornReady => {
            "此節點已具備 Longhorn 需要的 iSCSI initiator、NFS 用戶端、核心模組和 iscsid".to_owned()
        }
        Finding::LonghornMissing { needs } => format!(
            "Longhorn 無法在此節點連接磁碟區，缺少：{}。請執行 `sudo zeatend apply`",
            and_list(&needs.iter().map(need).collect::<Vec<_>>())
        ),
        Finding::NodeNameLocalhost => "節點名稱會是 localhost，無法從名稱看出警告指的是哪台機器。請用 host.nodeName 或「連線方式」畫面的「節點名稱」欄位設定其他名稱。".to_owned(),
        // Plan findings stay in English until zeatend#32 words them.
        Finding::MemoryLow { .. }
        | Finding::ReleaseUnpinned { .. }
        | Finding::ServerUnreachable { .. }
        | Finding::ServerFar { .. }
        | Finding::ServerTooFar { .. }
        | Finding::SameRegion
        | Finding::ServerPortsClosed { .. }
        | Finding::JoinPorts { .. }
        | Finding::UdpUnchecked { .. }
        | Finding::ServersHa
        | Finding::LocalStorage
        | Finding::TokenUnpinned => super::en::finding(finding),
    }
}

/// `都` before the verb, for a list of more than one item.
const fn all(names: &[String]) -> &'static str {
    if names.len() == 1 { "" } else { "都" }
}

/// How to set the kubelet's reserves on the nodes of `distribution`.
const fn reserves_fix(distribution: Distribution) -> &'static str {
    match distribution {
        Distribution::KubeSolo => "zeatend 目前還無法替 KubeSolo 設定（zeabur-oss/zeatend#4）",
        Distribution::K3s | Distribution::Rke2 => {
            "請在這些節點上執行 `sudo zeatend apply` 完成設定"
        }
    }
}

const fn port_use(port_use: PortUse) -> &'static str {
    match port_use {
        PortUse::KubernetesApi => "Kubernetes API",
        PortUse::K3sApiAndSupervisor => "Kubernetes API 和 K3s supervisor",
        PortUse::Rke2Supervisor => "RKE2 supervisor",
        PortUse::Kubelet => "kubelet",
        PortUse::EtcdClient => "etcd 用戶端",
        PortUse::EtcdPeer => "etcd 節點間通訊",
        PortUse::ServiceLbHttp => {
            "HTTP ingress，ServiceLB 在每個節點上替 LoadBalancer Service 占用此連接埠"
        }
        PortUse::ServiceLbHttps => {
            "HTTPS ingress，ServiceLB 在每個節點上替 LoadBalancer Service 占用此連接埠"
        }
        PortUse::KubeSoloHttp => "HTTP ingress，KubeSolo 將此主機的位址指派給 LoadBalancer Service",
        PortUse::KubeSoloHttps => {
            "HTTPS ingress，KubeSolo 將此主機的位址指派給 LoadBalancer Service"
        }
        PortUse::KubeSoloWebhook => "KubeSolo 指派節點的 webhook",
        PortUse::FlannelVxlan => "flannel VXLAN",
        PortUse::CanalVxlan => "Canal VXLAN",
    }
}
