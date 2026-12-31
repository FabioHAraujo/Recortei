//! Atualização automática, sem passar pelo instalador. É o mesmo modelo do
//! updater do Tauri usado no Zynko e nos apps da LowBloat:
//!
//! - pouco depois de abrir e depois de hora em hora, baixa o `latest.json` da
//!   última release no GitHub;
//! - havendo versão nova, baixa o executável da plataforma e confere a
//!   assinatura minisign (feita com `tauri signer sign`) com a chave pública
//!   embutida (`packaging/updater.pub`), inclusive se ela é daquele arquivo,
//!   com aquela versão no nome;
//! - roda `<novo> --version` para conferir que ele abre nesta máquina e troca
//!   o executável no lugar (`self-replace`). A versão nova vale no próximo
//!   início, e o menu da bandeja oferece "Reiniciar para atualizar";
//! - instalado por `.deb`/`.rpm` em `/usr` (ou `/opt`), baixa o pacote da
//!   release, confere a assinatura do mesmo jeito e guarda em
//!   `<config>/recortei/update/`. O menu da bandeja oferece "Atualizar para
//!   x.y.z": um clique abre o pedido de senha do sistema (polkit/pkexec) e o
//!   `dpkg`/`rpm` instala o pacote — o banco de pacotes fica em dia. O app
//!   fecha e o instalador o reabre já na versão nova;
//! - pacote do Arch, `/nix`, `/snap`, Flatpak ou pasta sem escrita e sem
//!   `pkexec`: só avisa que há versão nova.
//!
//! Fica desligado nas builds de debug e com `RECORTEI_NO_UPDATE=1`. Para
//! testar com outro servidor, `RECORTEI_UPDATE_URL` troca o endereço do
//! `latest.json` (a assinatura continua obrigatória).

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine;
use serde::Deserialize;
use winit::event_loop::EventLoopProxy;

use crate::app::UserEvent;
use crate::platform;

pub const MANIFEST_URL: &str =
    "https://github.com/FabioHAraujo/Recortei/releases/latest/download/latest.json";
pub const RELEASES_URL: &str = "https://github.com/FabioHAraujo/Recortei/releases";
/// Chave pública do updater, no formato do `tauri signer` (base64 do `.pub`
/// do minisign). A privada fica em `~/.tauri/recortei-updater.key` e nos
/// secrets do repositório.
const PUBLIC_KEY: &str = include_str!("../packaging/updater.pub");
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const FIRST_CHECK: Duration = Duration::from_secs(30);
const EVERY: Duration = Duration::from_secs(60 * 60);
const MAX_MANIFEST: u64 = 256 * 1024;
const MAX_BINARY: u64 = 64 * 1024 * 1024;
const MAX_PACKAGE: u64 = 128 * 1024 * 1024;

#[derive(Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    platforms: HashMap<String, Asset>,
    /// Pacotes por gerenciador (`deb`, `rpm`), para instalações em `/usr`.
    #[serde(default)]
    packages: HashMap<String, Asset>,
}

#[derive(Deserialize)]
struct Asset {
    url: String,
    signature: String,
}

/// Gerenciador de pacotes que instalou o Recortei em `/usr` ou `/opt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(windows, allow(dead_code))]
pub enum Pkg {
    Deb,
    Rpm,
}

impl Pkg {
    fn key(self) -> &'static str {
        match self {
            Pkg::Deb => "deb",
            Pkg::Rpm => "rpm",
        }
    }

    /// Nome do pacote na release; a assinatura vale para este nome.
    pub fn asset_name(self) -> &'static str {
        match self {
            Pkg::Deb => "recortei-linux-amd64.deb",
            Pkg::Rpm => "recortei-linux-x86_64.rpm",
        }
    }
}

/// O que dá para fazer com uma versão nova nesta instalação.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Mode {
    /// Troca o executável que está neste caminho.
    Replace(PathBuf),
    /// Instala o pacote novo com o gerenciador, via polkit (pede senha).
    #[cfg_attr(windows, allow(dead_code))]
    Package(Pkg),
    /// Só avisa (pacote sem suporte ou pasta sem escrita).
    Notify,
}

/// Resultado de uma verificação com versão nova.
enum Found {
    /// Já trocada no disco: vale ao reiniciar o executável deste caminho.
    Ready(String, PathBuf),
    /// Pacote baixado e conferido: vale ao instalá-lo (versão, arquivo).
    Package(String, PathBuf),
    /// Existe, mas a instalação não se atualiza sozinha.
    Available(String),
}

/// Chave da plataforma no `latest.json` (a mesma do Tauri: `windows-x86_64`, `linux-x86_64`).
pub fn platform_key() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Nome do executável de uma versão na release; a assinatura vale para este nome.
pub fn asset_name(version: &str, platform: &str) -> String {
    let ext = if platform.starts_with("windows") {
        ".exe"
    } else {
        ""
    };
    format!("recortei-{version}-{platform}{ext}")
}

/// Começa a verificar numa thread; o que achar chega como `UserEvent`.
pub fn start(proxy: EventLoopProxy<UserEvent>) {
    let off = std::env::var_os("RECORTEI_NO_UPDATE").is_some_and(|v| v != "0");
    if cfg!(debug_assertions) || off {
        return;
    }
    let Some(mode) = mode() else { return };
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        let mut announced: Option<String> = None;
        loop {
            match check(&mode, announced.as_deref()) {
                Ok(Some(Found::Ready(version, exe))) => {
                    let _ = proxy.send_event(UserEvent::UpdateReady(version, exe));
                    return; // o executável já é o novo; continua depois de reiniciar
                }
                Ok(Some(Found::Package(version, file))) => {
                    let _ = proxy.send_event(UserEvent::UpdatePackageReady(version, file));
                    return; // o pacote está no disco; o menu instala com um clique
                }
                Ok(Some(Found::Available(version))) => {
                    announced = Some(version.clone());
                    let _ = proxy.send_event(UserEvent::UpdateAvailable(version));
                }
                Ok(None) => {}
                Err(e) => eprintln!("Atualização: {e}"),
            }
            std::thread::sleep(EVERY);
        }
    });
}

fn mode() -> Option<Mode> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(target_os = "linux")]
    let exe = std::fs::canonicalize(&exe).ok()?;
    #[cfg(target_os = "linux")]
    {
        // /usr e /opt: se um gerenciador nosso instalou e o polkit está
        // disponível, atualiza pelo pacote (com senha); senão só avisa.
        if exe.starts_with("/usr") || exe.starts_with("/opt") {
            return Some(
                match owned_by(&exe).and_then(|p| has_pkexec().then_some(p)) {
                    Some(pkg) => Mode::Package(pkg),
                    None => Mode::Notify,
                },
            );
        }
        if ["/nix", "/snap", "/app"].iter().any(|p| exe.starts_with(p)) {
            return Some(Mode::Notify);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let system = ["/usr", "/opt", "/nix", "/snap", "/app"];
    #[cfg(not(target_os = "linux"))]
    if system.iter().any(|p| exe.starts_with(p)) {
        return Some(Mode::Notify);
    }
    if !writable(exe.parent()?) {
        return Some(Mode::Notify);
    }
    Some(Mode::Replace(exe))
}

/// Qual gerenciador instalou este executável, se foi um pacote nosso.
#[cfg(target_os = "linux")]
fn owned_by(exe: &Path) -> Option<Pkg> {
    let owns = |cmd: &str, args: &[&str]| {
        Command::new(cmd)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if owns("dpkg-query", &["-S", &exe.to_string_lossy()]) {
        Some(Pkg::Deb)
    } else if owns("rpm", &["-qf", &exe.to_string_lossy()]) {
        Some(Pkg::Rpm)
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn has_pkexec() -> bool {
    ["/usr/bin/pkexec", "/usr/local/bin/pkexec"]
        .iter()
        .any(|p| Path::new(p).is_file())
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".recortei-probe-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .user_agent(concat!("Recortei/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

fn download(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("falha ao baixar {url}: {e}"))?;
    resp.body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| format!("falha ao baixar {url}: {e}"))
}

fn check(mode: &Mode, announced: Option<&str>) -> Result<Option<Found>, String> {
    let agent = agent();
    let url = std::env::var("RECORTEI_UPDATE_URL").unwrap_or_else(|_| MANIFEST_URL.into());
    let manifest = download(&agent, &url, MAX_MANIFEST)?;
    let manifest: Manifest =
        serde_json::from_slice(&manifest).map_err(|e| format!("latest.json inválido: {e}"))?;
    let version = manifest.version.trim_start_matches('v').to_owned();
    if !is_newer(&version, CURRENT) || announced == Some(version.as_str()) {
        return Ok(None);
    }
    if let Mode::Package(pkg) = mode {
        let Some(asset) = manifest.packages.get(pkg.key()) else {
            // release ainda sem pacote assinado (ex.: anterior à 0.2.1)
            return Ok(Some(Found::Available(version)));
        };
        let bin = download(&agent, &asset.url, MAX_PACKAGE)?;
        verify(PUBLIC_KEY, &bin, &asset.signature, pkg.asset_name())?;
        let file = staged_package(&version, pkg)?;
        std::fs::write(&file, &bin)
            .map_err(|e| format!("falha ao gravar {}: {e}", file.display()))?;
        return Ok(Some(Found::Package(version, file)));
    }
    let platform = platform_key();
    let (Mode::Replace(exe), Some(asset)) = (mode, manifest.platforms.get(&platform)) else {
        return Ok(Some(Found::Available(version)));
    };
    let bin = download(&agent, &asset.url, MAX_BINARY)?;
    verify(
        PUBLIC_KEY,
        &bin,
        &asset.signature,
        &asset_name(&version, &platform),
    )?;
    install(exe, &bin, &version)?;
    Ok(Some(Found::Ready(version, exe.clone())))
}

/// Onde o pacote baixado espera o clique em "Atualizar":
/// `<config>/recortei/update/recortei-<versão>.<ext>`. Limpa pacotes de outras
/// versões que tenham sobrado.
fn staged_package(version: &str, pkg: &Pkg) -> Result<PathBuf, String> {
    let dir = crate::config::config_file()
        .parent()
        .ok_or("pasta de configuração inválida")?
        .join("update");
    std::fs::create_dir_all(&dir).map_err(|e| format!("falha ao criar {}: {e}", dir.display()))?;
    let ext = match pkg {
        Pkg::Deb => "deb",
        Pkg::Rpm => "rpm",
    };
    let file = dir.join(format!("recortei-{version}.{ext}"));
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for old in entries.flatten().map(|e| e.path()) {
            if old != file && old.extension().is_some_and(|e| e == ext) {
                let _ = std::fs::remove_file(old);
            }
        }
    }
    Ok(file)
}

/// `a` é mais nova que `b`? Compara `x.y.z` numericamente; sufixos (`-rc1`)
/// contam como anteriores à versão sem sufixo.
pub fn is_newer(a: &str, b: &str) -> bool {
    fn parse(v: &str) -> Option<(Vec<u64>, bool)> {
        let v = v.trim().trim_start_matches('v');
        let (core, pre) = match v.split_once('-') {
            Some((c, _)) => (c, true),
            None => (v, false),
        };
        let mut nums = core
            .split('.')
            .map(|p| p.parse().ok())
            .collect::<Option<Vec<u64>>>()?;
        nums.resize(3, 0);
        Some((nums, pre))
    }
    match (parse(a), parse(b)) {
        (Some((na, pa)), Some((nb, pb))) => na > nb || (na == nb && pb && !pa),
        _ => false,
    }
}

/// Confere a assinatura (`signature`: base64 do `.sig` do `tauri signer`) e
/// se ela foi feita para o arquivo `file` (o nome leva a versão).
pub fn verify(public_key: &str, bin: &[u8], signature: &str, file: &str) -> Result<(), String> {
    let b64 = |s: &str, what: &str| -> Result<String, String> {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(s.trim())
            .map_err(|e| format!("{what} inválida: {e}"))?;
        String::from_utf8(raw).map_err(|e| format!("{what} inválida: {e}"))
    };
    let pk = minisign_verify::PublicKey::decode(&b64(public_key, "chave pública")?)
        .map_err(|e| format!("chave pública inválida: {e}"))?;
    let sig = minisign_verify::Signature::decode(&b64(signature, "assinatura")?)
        .map_err(|e| format!("assinatura inválida: {e}"))?;
    pk.verify(bin, &sig, false)
        .map_err(|e| format!("assinatura não confere: {e}"))?;
    let expected = format!("file:{file}");
    if !sig.trusted_comment().split('\t').any(|f| f == expected) {
        return Err(format!(
            "a assinatura é de outro arquivo ({}), não de {file}",
            sig.trusted_comment()
        ));
    }
    Ok(())
}

/// Grava o executável novo ao lado do atual, confere que ele abre e diz a
/// versão certa, e troca o atual por ele.
fn install(exe: &Path, bin: &[u8], version: &str) -> Result<(), String> {
    let dir = exe.parent().ok_or("executável sem pasta")?;
    let tmp = dir.join(if cfg!(windows) {
        ".recortei-update.exe"
    } else {
        ".recortei-update"
    });
    let result = (|| {
        std::fs::write(&tmp, bin).map_err(|e| format!("falha ao gravar {}: {e}", tmp.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
        }
        check_runs(&tmp, version)?;
        self_replace::self_replace(&tmp).map_err(|e| format!("falha ao trocar o executável: {e}"))
    })();
    let _ = std::fs::remove_file(&tmp);
    result?;
    platform::set_installed_version(dir, version);
    Ok(())
}

/// `<novo> --version` tem de responder `recortei <versão>` em pouco tempo.
fn check_runs(exe: &Path, version: &str) -> Result<(), String> {
    let mut cmd = Command::new(exe);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("a versão nova não abre: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("a versão nova não respondeu ao --version".into());
            }
        }
    }
    let mut out = String::new();
    if let Some(mut s) = child.stdout.take() {
        let _ = s.read_to_string(&mut out);
    }
    let expected = format!("recortei {version}");
    if out.trim() != expected {
        return Err(format!(
            "a versão nova respondeu {:?} em vez de {expected:?}",
            out.trim()
        ));
    }
    Ok(())
}

/// Abre o executável (já atualizado) de novo e pede para ele esperar esta
/// instância fechar antes de assumir a bandeja.
pub fn relaunch(exe: &Path) -> Result<(), String> {
    Command::new(exe)
        .arg("--after-update")
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Lado do usuário no "Atualizar para x.y.z": abre o pedido de senha do
/// sistema (polkit) para rodar `recortei --apply-update <pacote>` como root.
/// O app antigo continua rodando até a instalação terminar; quem o fecha e
/// reabre na versão nova é o processo filho. Cancelar o diálogo não é erro.
#[cfg(target_os = "linux")]
pub fn install_package(file: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let out = Command::new("pkexec")
        .arg("env")
        .arg(format!("RECORTEI_PARENT_PID={}", std::process::id()))
        .args(
            ["DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY"]
                .iter()
                .filter_map(|k| std::env::var(k).ok().map(|v| format!("{k}={v}"))),
        )
        .arg(exe)
        .arg("--apply-update")
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("falha ao abrir o pedido de senha (pkexec): {e}"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        // 126: diálogo recusado; 127: sem agente de autenticação na sessão
        Some(126) | Some(127) => Err("atualização cancelada no pedido de senha".into()),
        _ => {
            let err = String::from_utf8_lossy(&out.stderr);
            let err = err.trim();
            Err(if err.is_empty() {
                format!("a instalação falhou ({})", out.status)
            } else {
                err.to_owned()
            })
        }
    }
}

/// Instala o pacote já baixado e conferido, como root, e reabre o app como o
/// usuário da sessão. Roda no processo filho do `pkexec` (`--apply-update`);
/// o pedido de senha é o diálogo do próprio polkit.
#[cfg(target_os = "linux")]
pub fn apply_package(file: &Path, pkg: Pkg) -> Result<(), String> {
    let uid: u32 = std::env::var("PKEXEC_UID")
        .ok()
        .and_then(|v| v.parse().ok())
        .ok_or("sem PKEXEC_UID: rode pelo pedido de senha do sistema")?;
    if !file.is_file() {
        return Err(format!("pacote não encontrado: {}", file.display()));
    }
    let status = match pkg {
        Pkg::Deb => Command::new("dpkg")
            .arg("-i")
            .arg(file)
            .status()
            .map_err(|e| format!("falha ao rodar dpkg: {e}"))?,
        Pkg::Rpm => Command::new("rpm")
            .arg("-U")
            .arg(file)
            .status()
            .map_err(|e| format!("falha ao rodar rpm: {e}"))?,
    };
    if !status.success() {
        return Err(format!("o gerenciador de pacotes falhou ({status})"));
    }
    let _ = std::fs::remove_file(file);
    relaunch_as(uid)
}

/// Reabre o Recortei como o usuário `uid`, com o ambiente da sessão dele
/// (DISPLAY, WAYLAND_DISPLAY, D-Bus), para a bandeja voltar ao normal.
#[cfg(target_os = "linux")]
fn relaunch_as(uid: u32) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new("runuser");
    cmd.arg("-u")
        .arg(format!("#{uid}"))
        .arg("--")
        .arg("env")
        .arg(format!("XDG_RUNTIME_DIR=/run/user/{uid}"))
        .arg(format!(
            "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/{uid}/bus"
        ));
    for key in ["DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY"] {
        if let Some(v) = std::env::var_os(key) {
            cmd.arg(format!("{key}={}", v.to_string_lossy()));
        }
    }
    cmd.arg(exe).arg("--after-update");
    if let Ok(pid) = std::env::var("RECORTEI_PARENT_PID") {
        if pid.parse::<u32>().is_ok() {
            cmd.arg(pid);
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("falha ao reabrir o Recortei: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Chave e assinatura descartáveis, geradas só para estes testes com
    // `tauri signer generate` / `tauri signer sign` (2.12.6).
    const TEST_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDk5RjlDNTE0NUZENzZDQ0EKUldUS2JOZGZGTVg1bVlGcVVpaXEvUnovTFdtOFVCMzBycXZqTHRmV2xib1VmUlo1czF1MFZwdW4K";
    const TEST_SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUS2JOZGZGTVg1bWFOdjcwaU4wekRvQmt2VUdBMDI5QnhNZkh6VU8xeDZTUU9teWNqeUtFdEhaWjF3MGx0VnlOZEtnNFFyYVoyek5xbkpXanJxb081cXlIUmhBU3ExZVFjPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk1MDU2MjU4CWZpbGU6cmVjb3J0ZWktOS45Ljktd2luZG93cy14ODZfNjQuZXhlCjFGRXhPYVdZcnJKd2dYa004UzdLS1oySmh1bWtjSkNMQnE1NG53NGY0M2VaSllhaGxPc01GUHRLME9TNzNUVFBlZ0dWN3A3MUV5YXNueCtsLzFPMERRPT0K";
    const TEST_BIN: &[u8] = b"binario de teste do Recortei\n";

    #[test]
    fn signature_round_trip() {
        let file = asset_name("9.9.9", "windows-x86_64");
        assert_eq!(file, "recortei-9.9.9-windows-x86_64.exe");
        verify(TEST_KEY, TEST_BIN, TEST_SIG, &file).unwrap();
    }

    #[test]
    fn rejects_tampered_binary() {
        let file = asset_name("9.9.9", "windows-x86_64");
        assert!(verify(TEST_KEY, b"outro conteudo\n", TEST_SIG, &file).is_err());
    }

    #[test]
    fn rejects_signature_for_another_file() {
        // assinatura válida, mas de outra versão: não serve para a 9.9.10
        let file = asset_name("9.9.10", "windows-x86_64");
        assert!(verify(TEST_KEY, TEST_BIN, TEST_SIG, &file).is_err());
    }

    #[test]
    fn rejects_other_key() {
        let file = asset_name("9.9.9", "windows-x86_64");
        assert!(verify(PUBLIC_KEY, TEST_BIN, TEST_SIG, &file).is_err());
    }

    #[test]
    fn embedded_key_parses() {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(PUBLIC_KEY.trim())
            .unwrap();
        minisign_verify::PublicKey::decode(std::str::from_utf8(&raw).unwrap()).unwrap();
    }

    #[test]
    fn versions() {
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("v0.1.10", "0.1.9"));
        assert!(is_newer("0.2", "0.1.5"));
        assert!(is_newer("0.2.0", "0.2.0-rc1"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.1"));
        assert!(!is_newer("0.2.0-rc1", "0.2.0"));
        assert!(!is_newer("lixo", "0.1.0"));
    }

    #[test]
    fn asset_names() {
        assert_eq!(
            asset_name("0.1.1", "linux-x86_64"),
            "recortei-0.1.1-linux-x86_64"
        );
    }

    #[test]
    fn manifest_with_packages() {
        let json = r#"{
            "version": "9.9.9",
            "platforms": {"linux-x86_64": {"url": "u", "signature": "s"}},
            "packages": {
                "deb": {"url": "d", "signature": "ds"},
                "rpm": {"url": "r", "signature": "rs"}
            }
        }"#;
        let m: Manifest = serde_json::from_slice(json.as_bytes()).unwrap();
        assert_eq!(m.packages[Pkg::Deb.key()].url, "d");
        assert_eq!(Pkg::Rpm.asset_name(), "recortei-linux-x86_64.rpm");
        // latest.json antigo, sem pacotes: continua válido
        let old: Manifest =
            serde_json::from_slice(br#"{"version":"0.1.1","platforms":{}}"#).unwrap();
        assert!(old.packages.is_empty());
    }
}
