//! Simplified Chinese, as written in mainland China.

use zeatend_plan::cluster::{Distribution, PortUse};
use zeatend_plan::finding::{Finding, Status, Topic, etcd_quorum};
use zeatend_plan::longhorn::{MODULES_FILE, MULTIPATH_FILE, Need};
use zeatend_plan::precondition::Stale;
use zeatend_plan::record::ZEATEND_VERSION;
use zeatend_plan::size::{to_gib, to_mib};
use zeatend_plan::steps::Step;

use super::{Joined, Key, Messages, Ready, Screen, Screens, gib, zh_list};

pub(super) const MESSAGES: Messages = Messages {
    checking_host: "正在检查主机",
    apply_stops: "apply 会在这些检查处停止，请先修复失败的项目。",
    host_not_ready: "主机尚未就绪，请修复失败的项目，再运行一次 apply",
    not_plan: |path, reason| {
        format!(
            "未做任何更改：{path} 不是此版本 zeatend 生成的计划（{reason}）。请重新运行 \
             `zeatend plan --output json`，并检查新的计划"
        )
    },
    stale,
    doctor_needs_root: "doctor 需要读取集群的文件和凭据，请以 root 身份运行（加上 sudo）",
    no_config_installer,
    no_config_defaults,
    following_unit,
    started_unit,
    telemetry_on: "zeatend 会发送版本、发行版和安装是否成功，帮助改进 Zeatend。加上 \
                   --no-telemetry 或设置 DO_NOT_TRACK=1 即可关闭。发送的内容见：\
                   https://oss.zeabur.com/zh-CN/docs/zeatend/reference/telemetry/",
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
        Screen::Server => "服务器",
        Screen::Access => "访问方式",
        Screen::Review => "确认",
        Screen::Install => "安装",
    },
    key: |key| match key {
        Key::Choose => "选择",
        Key::Next => "继续",
        Key::Back => "上一步",
        Key::Field => "下一项",
        Key::Language => "语言",
        Key::Quit => "退出",
        Key::Install => "开始安装",
        Key::Leave => "关闭界面，安装会继续",
        Key::Close => "关闭",
    },

    server_title: "服务器信息",
    host_name: "主机名",
    system: "系统",
    cpu: "CPU",
    memory: "内存",
    addresses: "地址",
    cpus: |n| format!("{n} 核"),
    private_address: |address| format!("{address}（内网）"),
    no_address: "无",
    distribution_title: "选择要安装的 Kubernetes",
    distribution_about: |distribution| match distribution {
        Distribution::KubeSolo => "单节点，资源占用最少，无法加入工作节点。",
        Distribution::K3s => "轻量，参照 RKE2 的 CIS 配置加固，以后可加入工作节点。",
        Distribution::Rke2 => "使用 RKE2 的 CIS 配置，适合三台服务器组成的控制平面。",
    },
    checks_title: "主机检查",
    checks_summary: |failed, warned| match (failed, warned) {
        (0, 0) => "全部通过".to_owned(),
        (0, w) => format!("{w} 项警告"),
        (f, 0) => format!("{f} 项失败"),
        (f, w) => format!("{f} 项失败，{w} 项警告"),
    },
    checks_stop: "修复失败的项目后，再运行一次 sudo zeatend。",

    access_title: "你的电脑如何连接到集群",
    access_private: "此服务器只有内网地址。你的电脑要用哪个地址连接？",
    access_public: "你的电脑会用此地址连接到 API 服务器。如果要用其他地址，请在下方修改。",
    field_address: "地址",
    field_address_hint: "API 服务器的证书会包含此地址，kubectl 才能连接。",
    field_name: "DNS 名称（选填）",
    field_name_hint: "指向此服务器的名称，也会加入证书。",
    field_node: "节点名称（选填）",
    field_node_hint: |name| format!("留空时，节点名称为 {name}。"),
    bad_address: "请输入 IP 地址，例如 203.0.113.7。",
    bad_name: "请输入 DNS 名称，例如 k8s.example.com。",
    bad_node: "请使用小写英文字母、数字、连字符（-）和点号（.），并以字母或数字开头和结尾。",

    review_title: "安装前确认",
    review_release: "Kubernetes",
    review_address: "地址",
    review_name: "DNS 名称",
    review_no_name: "未填写，kubectl 会用地址连接",
    review_node: "节点名称",
    review_config: "配置文件",
    review_next: "接下来的步骤",
    next_write: |path| format!("zeatend 会将这些选择写入 {path}。"),
    next_update: |path| format!("zeatend 会将这些选择保存到 {path}，其他配置保持不变。"),
    next_unit: "安装会在 systemd 单元中运行，SSH 连接断开也会继续。",
    next_follow: "再次运行 sudo zeatend 即可查看进度。",
    next_telemetry: "安装时会发送版本、发行版和安装是否成功，帮助改进 Zeatend。如需关闭，\
                     请先退出，再运行 sudo zeatend --no-telemetry。",

    install_title: "正在安装",
    install_unit: |unit| format!("在 {unit} 中运行"),
    install_elapsed: |time| format!("已用时 {time}"),
    install_starting: "正在准备安装",
    install_done: "集群已就绪。",
    install_failed: "安装失败。",
    duration: |minutes, seconds| {
        if minutes == 0 {
            format!("{seconds} 秒")
        } else {
            format!("{minutes} 分 {seconds} 秒")
        }
    },
    log_title: "日志",
    result_title: "接下来",
    result_more: "按 Enter 关闭界面后，终端会输出完整内容。",

    language_title: "语言",
    language_hint: "选择后立即切换。",
    language_needs_utf8: "终端需支持 UTF-8",

    reading_host: "正在读取主机信息",
    left: |unit| format!("安装会在 {unit} 中继续。运行 `sudo zeatend` 即可再次查看进度。"),
    needs_root: "请以 root 身份运行 zeatend：sudo zeatend",
    needs_systemd: "此主机未使用 systemd，无法打开界面。请先编写 /etc/zeatend/config.yaml，\
                    再运行 sudo zeatend apply --foreground",
    joins: |path| format!("{path} 会将此主机加入集群，请运行 sudo zeatend apply"),
};

const DONE: &str = "完成";

fn no_config_installer(config: &str, installer: &str) -> String {
    format!("找不到配置文件 {config}，改用 zeabur-installer 写入 {installer} 的发行版和主机设置。")
}

fn no_config_defaults(config: &str) -> String {
    format!("找不到配置文件 {config}，改用默认值：在此主机上安装 K3s。")
}

fn following_unit(unit: &str) -> String {
    format!("{unit} 正在执行安装，下面显示安装进度。")
}

fn started_unit(unit: &str) -> String {
    format!("安装在 {unit} 中运行。此会话结束后，运行 `sudo zeatend apply` 即可再次查看进度。")
}

fn starting_unit(unit: &str) -> String {
    format!("正在启动 {unit}，首次启动需要几分钟")
}

fn restarting_unit(unit: &str) -> String {
    format!("正在重启 {unit} 以应用新的配置")
}

fn restarting_canal(iface: &str) -> String {
    let iface = if iface.is_empty() {
        "默认路由"
    } else {
        iface
    };
    format!("正在逐个重启各节点的 Canal，改用 {iface}")
}

fn waiting_for_node(node: &str) -> String {
    format!("节点 {node}")
}

const fn step(step: Step) -> &'static str {
    match step {
        Step::CheckHost => "正在检查主机",
        Step::PrepareLonghorn => "正在为 Longhorn 准备此节点",
        Step::Download => "正在下载发行版",
        Step::WriteFiles => "正在写入配置文件",
        Step::PrepareHost => "正在准备主机",
        Step::InstallRelease => "正在安装发行版",
        Step::StartService => "正在启动服务",
        Step::WaitReady => "正在等待节点就绪",
        Step::WaitRemoved => "正在等待已关闭的组件移除完毕",
        Step::ProtectCertificates => "正在将证书设为仅 root 可读",
        Step::WaitAddons => "正在等待 CoreDNS 和 local-path 存储启动",
        Step::WriteRecord => "正在写入安装记录",
        Step::WriteKubeconfig => "正在写入 kubeconfig",
    }
}

fn ready(r: &Ready<'_>) -> String {
    let host = r.host.unwrap_or("<服务器地址>");
    let node = r.node;
    let sed = r.rewrite.map_or_else(String::new, |(from, to)| {
        format!("  sed -i.bak 's#{from}#{to}#' ~/.kube/{node}.yaml\n")
    });
    let mut text = format!(
        "{} 已在 {node} 上运行。\n\n在此服务器上列出节点：\n  {} get nodes -o wide\n\n\
         在你的电脑上使用此集群：\n  \
         mkdir -p ~/.kube\n  (umask 077; ssh <用户名>@{host} sudo cat {} > ~/.kube/{node}.yaml)\n{sed}  KUBECONFIG=~/.kube/{node}.yaml kubectl get nodes\n\n\
         持有此文件的人即拥有集群管理员权限，请像 SSH 密钥一样妥善保管。",
        r.cluster, r.kubectl, r.kubeconfig
    );
    if r.rewrite.is_none() {
        text.push_str(
            "如果你的电脑要用其他地址连接到服务器，请修改文件中的 `server:`，并将该地址加入 \
             host.tlsSan。",
        );
    }
    if r.add_nodes {
        text.push_str(
            "\n\n如需加入节点，请在此服务器上运行 `sudo zeatend node add`，它会输出需要在新主机上运行的命令。",
        );
    }
    text
}

fn joined(j: &Joined<'_>) -> String {
    let role = if j.server {
        "服务器"
    } else {
        "工作节点"
    };
    format!(
        "{} 已作为{role}加入集群。在服务器上列出节点：\n  {} get nodes -o wide",
        j.node, j.kubectl
    )
}

fn stale(stale: &Stale) -> String {
    let why = match stale {
        Stale::Writes => {
            "配置文件、此主机或 zeatend 已发生变化，现在运行 apply 执行的操作与文件中的计划不同"
                .to_owned()
        }
        Stale::File(path) => format!("生成计划后，{path} 已发生变化"),
        Stale::Release { reviewed, now } => format!(
            "生成计划时已安装的版本为 {}，现在为 {}",
            reviewed.as_deref().unwrap_or("（无）"),
            now.as_deref().unwrap_or("（无）")
        ),
        Stale::Record => "生成计划后，安装记录已发生变化".to_owned(),
    };
    format!("未做任何更改：{why}。请重新运行 `zeatend plan --output json`，检查新的计划后再应用。")
}

const fn status(status: Status) -> &'static str {
    match status {
        Status::Pass => "通过",
        Status::Warn => "警告",
        Status::Fail => "失败",
    }
}

const fn topic(topic: Topic) -> &'static str {
    match topic {
        Topic::Root => "root 权限",
        Topic::Systemd => "systemd",
        Topic::Time => "时钟",
        Topic::Swap => "交换空间",
        Topic::CrashKernel => "kdump 内存",
        Topic::OtherKubernetes => "其他 Kubernetes",
        Topic::Ports => "端口",
        Topic::DiskSpace => "磁盘空间",
        Topic::DiskEncryption => "磁盘加密",
        Topic::Docker => "Docker",
        Topic::Service => "服务",
        Topic::Api => "Kubernetes API",
        Topic::InstallRecord => "安装记录",
        Topic::Nodes => "节点",
        Topic::KubeletReserves => "kubelet 预留资源",
        Topic::SecretsEncryption => "Secret 加密",
        Topic::Gomemlimit => "GOMEMLIMIT",
        Topic::Storage => "存储",
        Topic::Downloads => "下载",
        Topic::Mirrors => "镜像源",
        Topic::NodeName => "节点名称",
        Topic::NetworkInterface => "网络接口",
        Topic::Iptables => "iptables",
        Topic::Localhost => "localhost",
        Topic::DnsSearch => "DNS 搜索域",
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
        Need::Package { program, apt, dnf } => {
            format!("{program}（软件包 {apt}，RHEL 上是 {dnf}）")
        }
        Need::ModulesFile => format!("开机时加载模块的 {MODULES_FILE}"),
        Need::Module { module } => format!("{module} 模块"),
        Need::Iscsid => "已启用且正在运行的 iscsid".to_owned(),
        Need::MultipathBlacklist => format!("让 multipathd 避开 Longhorn 磁盘的 {MULTIPATH_FILE}"),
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
        Finding::RootOk => "以 root 身份运行".to_owned(),
        Finding::RootNo => "请以 root 身份运行 apply（加上 sudo）".to_owned(),
        Finding::SystemdOk => "init 系统是 systemd".to_owned(),
        Finding::SystemdNo => {
            "Kubernetes 以 systemd 服务运行，但此主机未使用 systemd".to_owned()
        }
        Finding::TimeOk => "时钟已同步".to_owned(),
        Finding::TimeDrift => "时钟未同步，时间偏移会导致证书和令牌失效（运行 \
                               timedatectl set-ntp true）"
            .to_owned(),
        Finding::TimeUnknown => "无法用 timedatectl 确认时钟是否同步".to_owned(),
        Finding::SwapOff => "交换空间已关闭".to_owned(),
        Finding::SwapOn => "交换空间已开启，kubelet 要求关闭（运行 swapoff -a，并从 /etc/fstab \
                            删除交换空间的配置）"
            .to_owned(),
        Finding::SwapUnknown => "无法读取 /proc/swaps".to_owned(),
        Finding::CrashNone => "内核没有为 kdump 预留内存".to_owned(),
        Finding::CrashKept { kept_bytes } => format!(
            "内核为 kdump 预留了 {mib} MiB 内存，运行 sudo apt purge kdump-tools && sudo \
             update-grub 后重启即可释放", mib = to_mib(*kept_bytes)),
        Finding::OthersNone => "没有找到".to_owned(),
        Finding::OthersFound { found } => {
            let named: Vec<String> = found
                .iter()
                .map(|l| format!("{} 的 {}", l.distribution, l.path))
                .collect();
            format!("找到 {}，如果仍在运行，请先卸载", and_list(&named))
        }
        Finding::PortsFree { ports } => {
            let numbers: Vec<String> = ports.iter().map(u16::to_string).collect();
            format!("{} 都没有程序占用", and_list(&numbers))
        }
        Finding::PortsBusy { ports } => {
            let named: Vec<String> = ports
                .iter()
                .map(|p| format!("{}（{}）", p.port, port_use(p.purpose)))
                .collect();
            format!(
                "已有程序占用 {}，运行 `ss -ltnp` 可查看占用各端口的程序",
                named.join("、")
            )
        }
        Finding::DiskUnknown { path } => format!("无法读取 {path} 的可用空间"),
        Finding::DiskLow {
            free_bytes,
            path,
            needed_bytes,
        } => format!(
            "{path} 只剩 {} GiB 可用空间，集群的镜像和数据至少需要 {needed_gib} GiB",
            gib(*free_bytes), needed_gib = to_gib(*needed_bytes)),
        Finding::DiskTight {
            free_bytes,
            path,
            roomy_bytes,
        } => format!(
            "{path} 有 {} GiB 可用空间，建议为镜像、日志和存储卷预留 {roomy_gib} GiB 以上",
            gib(*free_bytes), roomy_gib = to_gib(*roomy_bytes)),
        Finding::DiskOk {
            free_bytes,
            path,
        } => format!("{path} 有 {} GiB 可用空间", gib(*free_bytes)),
        Finding::CryptYes { paths } => {
            let named: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
            let all = if paths.len() == 1 { "" } else { "都" };
            format!("{} {all}在 dm-crypt 设备上", and_list(&named))
        }
        Finding::CryptRequiredPlain { path } => {
            format!("设置了 host.requireEncryptedDisk，但 {path} 不在加密设备上")
        }
        Finding::CryptRequiredUnknown { path } => {
            format!("设置了 host.requireEncryptedDisk，但无法判断 {path} 是否加密")
        }
        Finding::CryptNo { path } => format!(
            "{path} 不在加密磁盘上，存储卷和数据库都会以未加密的形式保存。大多数 VPS \
             套餐无法事后加密磁盘，如需存放敏感数据，请选择服务商会加密磁盘的套餐。"
        ),
        Finding::CryptUnknown { path } => format!("无法判断 {path} 是否加密"),
        Finding::DockerNone => "没有 Docker，iptables 的 FORWARD 策略也不是 DROP".to_owned(),
        Finding::DockerFound { found } => format!(
            "此主机上有 Docker（{}）。Docker 会将 iptables 的 FORWARD 策略设为 DROP，导致 Pod \
             无法访问互联网。请先停止并卸载 Docker。",
            found.join("、")
        ),
        Finding::ForwardDrop => "iptables 的 FORWARD 策略是 DROP，Pod 无法访问互联网。请找出设置此\
                                 策略的程序（例如 Docker、ufw）并修改。"
            .to_owned(),
        Finding::InterfaceOk {
            interface,
            addresses,
        } => format!("节点以 {interface} 上的 {} 注册", and_list(addresses)),
        Finding::InterfaceMissing { interface } => format!(
            "此主机没有 {interface} 接口。请将 network.interface 设为 `ip link` 列出的接口。"
        ),
        Finding::InterfaceNoAddress { interface } => format!(
            "{interface} 没有节点可以注册的地址：没有 IPv4 地址，也没有非临时的 IPv6 地址。\
             请为此接口配置地址，或将 network.interface 设为其他接口。"
        ),
        Finding::InterfaceTailscale { interface, address } => format!(
            "{interface} 是 Tailscale 的接口：{address} 在 100.64.0.0/10 之内。Tailscale 会把 \
             flannel 的流量送回自己的隧道。请移除 network.interface，改用 K3s 的 Tailscale 集成，\
             做法见 https://oss.zeabur.com/zh-CN/docs/zeatend/operations/private-network/ 。"
        ),
        Finding::IptablesOk => "iptables-save 能读取主机的规则".to_owned(),
        Finding::IptablesUnreadable { command, error } => format!(
            "{command} 运行失败（{error}），Calico 和 kube-proxy 无法读取规则，也就无法启动。\
             可能有其他程序写入了 iptables 无法解析的 nftables 规则。如果是 Tailscale，请改用 \
             iptables 模式，做法见 https://oss.zeabur.com/zh-CN/docs/zeatend/operations/private-network/ 。"
        ),
        Finding::LocalhostOk => "/etc/hosts 把 localhost 指向 ::1".to_owned(),
        Finding::LocalhostIpv4 => "/etc/hosts 未将 localhost 指向 ::1。节点只有 IPv6 地址时，\
                                   RKE2 的控制平面和 kube-proxy 只会监听 ::1，访问 localhost \
                                   的健康检查会失败。请在 ::1 那一行加上 localhost：\
                                   `::1 localhost ip6-localhost ip6-loopback`。"
            .to_owned(),
        Finding::DnsSearchOk { domains } => {
            format!("查询 {} 下的虚构名称时得到 NXDOMAIN", and_list(domains))
        }
        Finding::DnsSearchExists { domains } => {
            let domains = and_list(domains);
            format!(
                "查询 {domains} 下的虚构名称时没有得到 NXDOMAIN，好像名称存在。Pod \
                 会先在名称后面加上各个搜索域来查询，而 musl 的解析器拿到这个响应就会停止，\
                 所以 Alpine 镜像中的程序和 Zeabur Builder 会找不到 api.github.com \
                 这类名称。请从主机的 DNS 配置中删除 {domains}，也就是 /etc/resolv.conf 的 \
                 search 那一行，或写入这一行的配置。"
            )
        }
        Finding::DnsSearchUnknown { domain, reason } => {
            format!("无法向 DNS 查询 {domain} 下的虚构名称（{reason}）")
        }
        Finding::WorkerVerified { worker, peer } => format!("{worker} 已就绪且可调度。{worker} 和 {peer} 上的 Pod 可双向通信。已删除测试命名空间。"),
        Finding::WorkerFailed { worker, reason } => format!("无法验证 {worker}：{reason}"),
        Finding::WorkerCapacity { cpu_millis, memory_bytes } => format!("自 node add 以来，集群可分配的 CPU 变化为 {cpu_millis:+}m，内存变化为 {}。", super::memory_change(*memory_bytes)),
        Finding::WorkerCapacityUnknown => "无法比较容量。请在添加下一个节点前，回到生成加入配置的服务器执行。".to_owned(),
        Finding::NotInstalled => {
            "此主机未安装 K3s、RKE2 或 KubeSolo，请用 `sudo zeatend apply` 安装".to_owned()
        }
        Finding::DownloadsOk { url } => format!("{url} 可以连接"),
        Finding::DownloadsNo { url, reason } => format!(
            "无法连接到 {url}（{reason}），请按照 \
             https://oss.zeabur.com/zh-CN/docs/zeatend/get-started/without-github/ 在配置文件里设置 proxy.https 代理"
        ),
        Finding::MirrorOk { endpoint } => format!("镜像源 {endpoint} 可以连接"),
        Finding::MirrorNo { endpoint, reason } => {
            format!(
                "无法连接到镜像源 {endpoint}（{reason}），镜像会改从下一个镜像源或镜像仓库本身拉取"
            )
        }
        Finding::ServiceEnvironmentReplaced { path } => format!("K3s 安装程序会覆盖 {path}。应用前，请将 etcd 快照凭据等设置移至独立文件，再通过 systemd drop-in 的 EnvironmentFile 加载。"),
        Finding::ServiceRunning { unit } => format!("{unit} 正在运行"),
        Finding::ServiceDisabled { unit } => format!("{unit} 未设置为开机自动启动。请运行 sudo systemctl enable {unit}。"),
        Finding::ServiceStopped { unit } => format!(
            "{unit} 未运行，请用 `sudo journalctl -u {unit} -n 100` 查看原因，再用 `sudo \
             systemctl restart {unit}` 重启"
        ),
        Finding::ApiReady => "API 服务器有响应 /readyz".to_owned(),
        Finding::ApiDown { unit } => format!(
            "API 服务器 30 秒内没有响应 /readyz，用 `sudo journalctl -u {unit} -n 100` 查看原因"
        ),
        Finding::RecordOk { writer } => format!("安装记录由 {writer} 写入"),
        Finding::RecordMissing { path } => format!(
            "{path} 没有安装记录：此节点不是由 zeatend 安装，或 apply 未运行完毕。请运行 `sudo \
             zeatend apply`。"
        ),
        Finding::RecordNewer { zeatend_version } => format!(
            "安装记录由 zeatend {zeatend_version} 写入，当前运行的是 zeatend {ZEATEND_VERSION}。请改用 \
             zeatend {zeatend_version} 或更新的版本。"
        ),
        Finding::NodesReady { names } => format!("{} {}已就绪", and_list(names), all(names)),
        Finding::NodesNotReady { names, command } => {
            format!("{} 尚未就绪，用 `{command}` 查看原因", and_list(names))
        }
        Finding::NodesNone { unit } => format!(
            "集群没有任何节点，请用 `sudo journalctl -u {unit} -n 100` 查看 kubelet 未注册的原因"
        ),
        Finding::EtcdReady { members } => {
            let spare = members.len() - etcd_quorum(members.len());
            format!("etcd 在 {} 上运行，{}已就绪，其中 {spare} 台宕机时控制平面仍会运行", and_list(members), all(members))
        }
        Finding::EtcdTwo { members } => format!("etcd 只在 {} 两台 server 上运行，任何一台宕机，控制平面就会停止运行。请用 `zeatend node add --role server` 加入第三台 server。", and_list(members)),
        Finding::EtcdDown { down, members } => {
            format!("{} 尚未就绪。etcd 的 {members} 个成员中至少要有 {} 个在运行，少于此数目时控制平面就会停止运行", and_list(down), etcd_quorum(*members))
        }
        Finding::NodesUnknown { reason } => format!("无法读取节点：{reason}"),
        Finding::ReservesSet { names } => format!(
            "{} 的 kubelet {}为系统预留了足够的内存",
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
                "Pod 无法使用的内存：{}，少于系统空闲时需要的 {} MiB，Pod \
                 可能占用系统和 kubelet 需要的内存（未设置 system-reserved 或 \
                 kube-reserved）。{}。",
                kept.join("、"),
                to_mib(*needed_bytes),
                reserves_fix(*distribution)
            )
        }
        Finding::ReservesUnknown { name } => {
            format!("节点 {name} 没有报告内存容量或可分配的内存")
        }
        Finding::GomemlimitOk { memory } => format!(
            "k3s server 的 heap 目标是 {} MiB，至少是存活 heap {} MiB 的两倍，GOMEMLIMIT 为 {} MiB",
            to_mib(memory.goal_bytes), to_mib(memory.live_bytes), to_mib(memory.limit_bytes)
        ),
        Finding::GomemlimitBinding { memory, suggested } => format!(
            "GOMEMLIMIT 限制了 heap 的增长：k3s server 的存活 heap 是 {} MiB，heap 目标大小为 {} \
             MiB，上限为 {} MiB{}，导致垃圾回收更频繁。请在配置文件中设置 `{}`，替换原有的 \
             `memory` 配置，再运行 `sudo zeatend apply`，K3s 会重启",
            to_mib(memory.live_bytes),
            to_mib(memory.goal_bytes),
            to_mib(memory.limit_bytes),
            if memory.limiter_cycle > 0 {
                format!("，GC CPU 限制器也在第 {} 次回收时开启过", memory.limiter_cycle)
            } else {
                String::new()
            },
            super::en::preset_yaml(*suggested)
        ),
        Finding::GomemlimitUnknown { reason } => {
            format!("无法读取 k3s server 的指标：{reason}")
        }
        Finding::SecretsEncrypted { provider } => {
            format!("API 服务器以加密形式存储 Secret（{provider}）")
        }
        Finding::SecretsPlain { distribution } => format!(
            "API 服务器以未加密形式存储 Secret，用 `sudo {} secrets-encrypt status` 查看状态",
            distribution.distribution().id()
        ),
        Finding::LonghornReady => {
            "此节点已具备 Longhorn 需要的 iSCSI initiator、NFS 客户端、内核模块和 iscsid".to_owned()
        }
        Finding::LonghornMissing { needs } => format!(
            "Longhorn 无法在此节点连接存储卷，缺少：{}。请运行 `sudo zeatend apply`",
            and_list(&needs.iter().map(need).collect::<Vec<_>>())
        ),
        Finding::NodeNameLocalhost => "节点名称会是 localhost，无法从名称看出警告指的是哪台机器。请用 host.nodeName 或“访问方式”页面的“节点名称”字段设置其他名称。".to_owned(),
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
        Distribution::KubeSolo => "zeatend 目前还无法为 KubeSolo 设置（zeabur-oss/zeatend#4）",
        Distribution::K3s | Distribution::Rke2 => {
            "请在这些节点上运行 `sudo zeatend apply` 完成设置"
        }
    }
}

const fn port_use(port_use: PortUse) -> &'static str {
    match port_use {
        PortUse::KubernetesApi => "Kubernetes API",
        PortUse::K3sApiAndSupervisor => "Kubernetes API 和 K3s supervisor",
        PortUse::Rke2Supervisor => "RKE2 supervisor",
        PortUse::Kubelet => "kubelet",
        PortUse::EtcdClient => "etcd 客户端",
        PortUse::EtcdPeer => "etcd 节点间通信",
        PortUse::ServiceLbHttp => {
            "HTTP ingress，ServiceLB 在每个节点上为 LoadBalancer Service 占用此端口"
        }
        PortUse::ServiceLbHttps => {
            "HTTPS ingress，ServiceLB 在每个节点上为 LoadBalancer Service 占用此端口"
        }
        PortUse::KubeSoloHttp => "HTTP ingress，KubeSolo 将此主机的地址分配给 LoadBalancer Service",
        PortUse::KubeSoloHttps => {
            "HTTPS ingress，KubeSolo 将此主机的地址分配给 LoadBalancer Service"
        }
        PortUse::KubeSoloWebhook => "KubeSolo 分配节点的 webhook",
        PortUse::FlannelVxlan => "flannel VXLAN",
        PortUse::CanalVxlan => "Canal VXLAN",
    }
}
