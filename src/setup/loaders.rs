//! Multi-version Minecraft catalog and mod loader installers (Vanilla, Fabric,
//! Quilt, Forge, NeoForge).

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use zip::ZipArchive;

use crate::offline::{Library, Version, safe_segment};

use super::{
    Progress, RemoteFile,
    download::{
        FileJob, checked_relative, download_files, download_installer_bytes, get_metadata,
        get_optional_metadata, write_atomic,
    },
};

pub const VERSION_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum LoaderKind {
    #[default]
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl LoaderKind {
    pub const ALL: [Self; 5] = [
        Self::Vanilla,
        Self::Fabric,
        Self::Quilt,
        Self::Forge,
        Self::NeoForge,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Vanilla => "Vanilla",
            Self::Fabric => "Fabric",
            Self::Quilt => "Quilt",
            Self::Forge => "Forge",
            Self::NeoForge => "NeoForge",
        }
    }

    pub fn modrinth_slug(self) -> &'static str {
        match self {
            Self::Vanilla => "vanilla",
            Self::Fabric => "fabric",
            Self::Quilt => "quilt",
            Self::Forge => "forge",
            Self::NeoForge => "neoforge",
        }
    }

    pub fn is_modded(self) -> bool {
        self != Self::Vanilla
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum McVersionType {
    Release,
    Snapshot,
    OldBeta,
    OldAlpha,
}

impl McVersionType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Release => "Release",
            Self::Snapshot => "Snapshot",
            Self::OldBeta => "Beta",
            Self::OldAlpha => "Alpha",
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McVersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: McVersionType,
}

#[derive(Deserialize)]
struct ManifestResponse {
    versions: Vec<McVersionEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoaderVersion {
    pub version: String,
    pub stable: bool,
}

pub async fn fetch_mc_versions(client: &Client) -> Result<Vec<McVersionEntry>> {
    let bytes = get_metadata(client, VERSION_MANIFEST_URL).await?;
    let manifest: ManifestResponse =
        serde_json::from_slice(&bytes).context("Invalid Mojang version manifest.")?;
    Ok(manifest.versions)
}

pub async fn fetch_loader_versions(
    client: &Client,
    loader: LoaderKind,
    mc_version: &str,
) -> Result<Vec<LoaderVersion>> {
    ensure!(safe_segment(mc_version), "Invalid Minecraft version.");
    match loader {
        LoaderKind::Vanilla => Ok(Vec::new()),
        LoaderKind::Fabric => {
            #[derive(Deserialize)]
            struct Entry {
                loader: Info,
            }
            #[derive(Deserialize)]
            struct Info {
                version: String,
                #[serde(default)]
                stable: bool,
            }
            let url = format!("https://meta.fabricmc.net/v2/versions/loader/{mc_version}");
            let bytes = get_metadata(client, &url).await?;
            let entries: Vec<Entry> = serde_json::from_slice(&bytes)?;
            Ok(entries
                .into_iter()
                .map(|e| LoaderVersion {
                    version: e.loader.version,
                    stable: e.loader.stable,
                })
                .collect())
        }
        LoaderKind::Quilt => {
            #[derive(Deserialize)]
            struct Entry {
                loader: Info,
            }
            #[derive(Deserialize)]
            struct Info {
                version: String,
            }
            let url = format!("https://meta.quiltmc.org/v3/versions/loader/{mc_version}");
            let bytes = get_metadata(client, &url).await?;
            let entries: Vec<Entry> = serde_json::from_slice(&bytes)?;
            Ok(entries
                .into_iter()
                .map(|e| {
                    let beta = e.loader.version.contains("beta")
                        || e.loader.version.contains("alpha")
                        || e.loader.version.contains("pre");
                    LoaderVersion {
                        version: e.loader.version,
                        stable: !beta,
                    }
                })
                .collect())
        }
        LoaderKind::Forge => fetch_forge_versions(client, mc_version).await,
        LoaderKind::NeoForge => fetch_neoforge_versions(client, mc_version).await,
    }
}

async fn fetch_forge_versions(client: &Client, mc_version: &str) -> Result<Vec<LoaderVersion>> {
    #[derive(Deserialize)]
    struct Promotions {
        promos: BTreeMap<String, String>,
    }
    let mut versions = Vec::new();
    let mut recommended: Option<String> = None;
    let mut latest: Option<String> = None;

    if let Ok(promo_bytes) = get_metadata(
        client,
        "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json",
    )
    .await
        && let Ok(promo) = serde_json::from_slice::<Promotions>(&promo_bytes)
    {
        recommended = promo
            .promos
            .get(&format!("{mc_version}-recommended"))
            .cloned();
        latest = promo.promos.get(&format!("{mc_version}-latest")).cloned();
    }

    if let Ok(Some(meta_bytes)) = get_optional_metadata(
        client,
        "https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml",
    )
    .await
    {
        let xml = String::from_utf8_lossy(&meta_bytes);
        let prefix = format!("{mc_version}-");
        let mut parsed: Vec<String> = parse_maven_versions(&xml)
            .into_iter()
            .filter_map(|v| v.strip_prefix(&prefix).map(str::to_owned))
            .collect();
        parsed.reverse();
        for v in parsed {
            let stable = recommended.as_deref() == Some(v.as_str());
            versions.push(LoaderVersion { version: v, stable });
        }
    }

    if versions.is_empty() {
        for (v, stable) in [(recommended, true), (latest, false)] {
            if let Some(ver) = v
                && !versions.iter().any(|x| x.version == ver)
            {
                versions.push(LoaderVersion {
                    version: ver,
                    stable,
                });
            }
        }
    }
    Ok(versions)
}

async fn fetch_neoforge_versions(client: &Client, mc_version: &str) -> Result<Vec<LoaderVersion>> {
    let Some(prefix) = neoforge_prefix_for_mc(mc_version) else {
        return Ok(Vec::new());
    };
    let bytes = get_metadata(
        client,
        "https://maven.neoforged.net/releases/net/neoforged/neoforge/maven-metadata.xml",
    )
    .await?;
    let xml = String::from_utf8_lossy(&bytes);
    let mut matched: Vec<LoaderVersion> = parse_maven_versions(&xml)
        .into_iter()
        .filter(|v| v.starts_with(&prefix))
        .map(|v| LoaderVersion {
            stable: !v.contains("alpha") && !v.contains("beta"),
            version: v,
        })
        .collect();
    matched.reverse();
    Ok(matched)
}

pub fn neoforge_prefix_for_mc(mc_version: &str) -> Option<String> {
    let parts: Vec<&str> = mc_version.split('.').collect();
    match parts.as_slice() {
        ["1", "20", "1"] => Some("47.1.".to_owned()),
        ["1", minor, patch] => {
            let minor_num: u32 = minor.parse().ok()?;
            if minor_num < 20 {
                return None;
            }
            Some(format!("{minor}.{patch}."))
        }
        ["1", minor] => {
            let minor_num: u32 = minor.parse().ok()?;
            if minor_num < 20 {
                return None;
            }
            Some(format!("{minor}.0."))
        }
        _ => None,
    }
}

fn parse_maven_versions(xml: &str) -> Vec<String> {
    let mut versions = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<version>") {
        let after = &rest[start + 9..];
        let Some(end) = after.find("</version>") else {
            break;
        };
        let v = after[..end].trim();
        if !v.is_empty() {
            versions.push(v.to_owned());
        }
        rest = &after[end + 10..];
    }
    versions
}

/// Installed loader profile ID (e.g. `1.21.1`, `fabric-loader-0.16.14-1.21.1`, `quilt-loader-...`,
/// `1.21.1-forge-52.0.38`, `neoforge-21.1.77`).
pub fn expected_version_id(
    mc_version: &str,
    loader: LoaderKind,
    loader_version: Option<&str>,
) -> String {
    match (loader, loader_version) {
        (LoaderKind::Vanilla, _) => mc_version.to_owned(),
        (LoaderKind::Fabric, Some(lv)) => format!("fabric-loader-{lv}-{mc_version}"),
        (LoaderKind::Quilt, Some(lv)) => format!("quilt-loader-{lv}-{mc_version}"),
        (LoaderKind::Forge, Some(lv)) => format!("{mc_version}-forge-{lv}"),
        (LoaderKind::NeoForge, Some(lv)) => format!("neoforge-{lv}"),
        _ => mc_version.to_owned(),
    }
}

/// Install a Fabric or Quilt JSON profile and return the parsed `Version`, raw JSON bytes,
/// and required Maven library jobs.
pub async fn fetch_meta_loader_profile(
    client: &Client,
    mc_version: &str,
    loader: LoaderKind,
    loader_version: &str,
) -> Result<(Version, Vec<u8>)> {
    ensure!(safe_segment(mc_version), "Invalid Minecraft version.");
    ensure!(safe_segment(loader_version), "Invalid loader version.");
    let url = match loader {
        LoaderKind::Fabric => {
            format!(
                "https://meta.fabricmc.net/v2/versions/loader/{mc_version}/{loader_version}/profile/json"
            )
        }
        LoaderKind::Quilt => {
            format!(
                "https://meta.quiltmc.org/v3/versions/loader/{mc_version}/{loader_version}/profile/json"
            )
        }
        _ => bail!("Not a metadata-based loader."),
    };
    let data = get_metadata(client, &url).await?;
    let profile: Version = serde_json::from_slice(&data)
        .with_context(|| format!("Invalid {} profile JSON.", loader.label()))?;
    ensure!(
        profile.inherits_from.as_deref() == Some(mc_version),
        "{} returned an incompatible profile.",
        loader.label()
    );
    Ok((profile, data))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallProfile {
    #[serde(default)]
    spec: Option<u32>,
    #[serde(default)]
    libraries: Vec<Library>,
    #[serde(default)]
    data: HashMap<String, DataEntry>,
    #[serde(default)]
    processors: Vec<Processor>,
    // Legacy pre-1.13 Forge installer format
    #[serde(default)]
    install: Option<LegacyInstall>,
    #[serde(default)]
    version_info: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct DataEntry {
    client: String,
}

#[derive(Deserialize)]
struct Processor {
    #[serde(default)]
    sides: Vec<String>,
    jar: String,
    #[serde(default)]
    classpath: Vec<String>,
    #[serde(default)]
    args: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyInstall {
    #[serde(default)]
    file_path: String,
    #[serde(default)]
    path: String,
}

/// Download & install Forge or NeoForge via its official installer JAR.
pub async fn install_installer_loader(
    client: &Client,
    files: &Path,
    java: &Path,
    mc_version: &str,
    loader: LoaderKind,
    loader_version: &str,
    progress: &watch::Sender<Progress>,
) -> Result<String> {
    ensure!(safe_segment(mc_version), "Invalid Minecraft version.");
    ensure!(safe_segment(loader_version), "Invalid loader version.");

    let (installer_url, default_repo) = match loader {
        LoaderKind::Forge => (
            format!(
                "https://maven.minecraftforge.net/net/minecraftforge/forge/{mc_version}-{loader_version}/forge-{mc_version}-{loader_version}-installer.jar"
            ),
            "https://maven.minecraftforge.net",
        ),
        LoaderKind::NeoForge => (
            format!(
                "https://maven.neoforged.net/releases/net/neoforged/neoforge/{loader_version}/neoforge-{loader_version}-installer.jar"
            ),
            "https://maven.neoforged.net/releases",
        ),
        _ => bail!("Unsupported installer loader."),
    };

    progress.send_replace(Progress::phase("Downloading mod loader installer"));
    let installer_bytes = download_installer_bytes(client, &installer_url).await?;
    let expected_sha1 = fetch_sha1_sidecar(client, &installer_url)
        .await
        .with_context(|| {
            format!("Missing SHA-1 checksum sidecar for {loader_version} installer.")
        })?;
    let actual_sha1 = sha1_smol::Sha1::from(&installer_bytes).digest().to_string();
    ensure!(
        actual_sha1.eq_ignore_ascii_case(&expected_sha1),
        "Loader installer checksum mismatch (expected {expected_sha1}, got {actual_sha1})."
    );

    let temp_dir = tempfile::tempdir_in(files.parent().unwrap_or(files))?;
    let installer_path = temp_dir.path().join("installer.jar");
    tokio::fs::write(&installer_path, &installer_bytes).await?;

    // Extract bundled `maven/` entries + read JSON metadata synchronously.
    let files_owned = files.to_path_buf();
    let temp_owned = temp_dir.path().to_path_buf();
    let installer_for_zip = installer_path.clone();
    let (install_profile, version_bytes, version_id) = tokio::task::spawn_blocking(move || {
        let mut archive = ZipArchive::new(fs::File::open(&installer_for_zip)?)?;
        extract_bundled_maven(&mut archive, &files_owned.join("libraries"))?;

        let ip_bytes = read_zip_entry(&mut archive, "install_profile.json")
            .context("Installer is missing install_profile.json.")?;
        let install_profile: InstallProfile =
            serde_json::from_slice(&ip_bytes).context("Invalid install_profile.json.")?;

        // Modern (spec >= 1) carries separate `version.json`; legacy embeds `versionInfo`.
        let (version_bytes, version_id) =
            if let Ok(vb) = read_zip_entry(&mut archive, "version.json") {
                let parsed: Version =
                    serde_json::from_slice(&vb).context("Invalid loader version.json.")?;
                let id = parsed.id.clone();
                (vb, id)
            } else if let Some(info) = &install_profile.version_info {
                let vb = serde_json::to_vec_pretty(info)?;
                let parsed: Version = serde_json::from_slice(&vb)?;
                let id = parsed.id.clone();
                if let Some(legacy) = &install_profile.install
                    && !legacy.file_path.is_empty()
                    && !legacy.path.is_empty()
                {
                    let rel = maven_coord_to_relative(&legacy.path)?;
                    let dest = files_owned.join("libraries").join(rel);
                    if let Ok(jar_bytes) = read_zip_entry(&mut archive, &legacy.file_path) {
                        write_atomic(&dest, &jar_bytes)?;
                    }
                }
                (vb, id)
            } else {
                bail!("Loader installer has neither version.json nor versionInfo.");
            };

        // Extract `/data/...` entries referenced by `install_profile.data` for client processors.
        for entry in install_profile.data.values() {
            if let Some(stripped) = entry.client.strip_prefix('/') {
                let rel = Path::new(stripped);
                checked_relative(rel)?;
                let target = temp_owned.join("data").join(rel);
                if let Ok(bytes) = read_zip_entry(&mut archive, stripped) {
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(&target, bytes)?;
                }
            }
        }
        Ok::<_, anyhow::Error>((install_profile, version_bytes, version_id))
    })
    .await??;

    let version_meta: Version = serde_json::from_slice(&version_bytes)?;
    let mut jobs = BTreeMap::new();
    for lib in install_profile
        .libraries
        .iter()
        .chain(version_meta.libraries.iter())
    {
        if !lib.applies() {
            continue;
        }
        if let Some(job) = library_to_job(client, lib, default_repo).await? {
            jobs.insert(job.relative.clone(), job);
        }
    }

    // Ensure processor JARs and classpaths are also downloaded.
    for proc in &install_profile.processors {
        if !proc.sides.is_empty() && !proc.sides.iter().any(|s| s == "client") {
            continue;
        }
        for coord in std::iter::once(&proc.jar).chain(proc.classpath.iter()) {
            let rel = PathBuf::from("libraries").join(maven_coord_to_relative(coord)?);
            let existing_ok = files
                .join(&rel)
                .metadata()
                .map(|m| m.is_file() && m.len() > 0)
                .unwrap_or(false);
            if !existing_ok && !jobs.contains_key(&rel) {
                let job = resolve_maven_coord_job(client, coord, default_repo).await?;
                jobs.insert(job.relative.clone(), job);
            }
        }
    }

    if !jobs.is_empty() {
        download_files(
            client,
            files,
            None,
            jobs.into_values().collect(),
            "Downloading mod loader libraries",
            progress,
        )
        .await?;
    }

    // Run client-side processors (for modern Forge / NeoForge).
    if install_profile.spec.unwrap_or(0) >= 1 && !install_profile.processors.is_empty() {
        let client_processors: Vec<_> = install_profile
            .processors
            .iter()
            .filter(|p| p.sides.is_empty() || p.sides.iter().any(|s| s == "client"))
            .collect();
        let total = client_processors.len();
        for (idx, proc) in client_processors.iter().enumerate() {
            progress.send_replace(Progress {
                label: "Patching game files for mod loader",
                done: idx,
                total,
            });
            let java = java.to_path_buf();
            let files_dir = files.to_path_buf();
            let temp_root = temp_dir.path().to_path_buf();
            let installer = installer_path.clone();
            let mc_jar = files
                .join("versions")
                .join(mc_version)
                .join(format!("{mc_version}.jar"));
            let data_map: BTreeMap<String, String> = install_profile
                .data
                .iter()
                .map(|(k, v)| (k.clone(), v.client.clone()))
                .collect();
            let jar_coord = proc.jar.clone();
            let cp_coords = proc.classpath.clone();
            let args = proc.args.clone();
            tokio::task::spawn_blocking(move || {
                run_processor(
                    &java, &files_dir, &temp_root, &installer, &mc_jar, &data_map, &jar_coord,
                    &cp_coords, &args,
                )
            })
            .await??;
        }
    }

    ensure!(
        safe_segment(&version_id),
        "Invalid loader version identifier: {version_id}."
    );
    let out_path = files
        .join("versions")
        .join(&version_id)
        .join(format!("{version_id}.json"));
    write_atomic(&out_path, &version_bytes)?;
    Ok(version_id)
}

pub async fn library_to_job(
    client: &Client,
    lib: &Library,
    fallback_repo: &str,
) -> Result<Option<FileJob>> {
    let relative = lib.path(Path::new(""))?;
    let artifact = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref());
    if let Some(source) = artifact.and_then(|a| a.source.clone()) {
        if source.url.is_empty() {
            return Ok(None);
        }
        return Ok(Some(FileJob {
            source,
            relative,
            executable: false,
        }));
    }
    let repo = lib.url.as_deref().unwrap_or(fallback_repo);
    let maven_path = relative.strip_prefix("libraries")?;
    let path_str = maven_path.display().to_string().replace('\\', "/");
    let url = format!("{}/{}", repo.trim_end_matches('/'), path_str);
    let sha1 = fetch_sha1_sidecar(client, &url).await.unwrap_or_default();
    Ok(Some(FileJob {
        source: RemoteFile {
            url,
            sha1,
            size: None,
        },
        relative,
        executable: false,
    }))
}

async fn resolve_maven_coord_job(
    client: &Client,
    coord: &str,
    primary_repo: &str,
) -> Result<FileJob> {
    let maven_rel = maven_coord_to_relative(coord)?;
    let path_str = maven_rel.display().to_string().replace('\\', "/");
    let relative = PathBuf::from("libraries").join(&maven_rel);
    for repo in [
        primary_repo,
        "https://libraries.minecraft.net",
        "https://repo1.maven.org/maven2",
        "https://maven.neoforged.net/releases",
        "https://maven.minecraftforge.net",
    ] {
        let url = format!("{}/{}", repo.trim_end_matches('/'), path_str);
        if let Ok(Some(sha1_bytes)) = get_optional_metadata(client, &format!("{url}.sha1")).await {
            let sha1 = String::from_utf8_lossy(&sha1_bytes)
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_owned();
            if sha1.len() == 40 && sha1.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Ok(FileJob {
                    source: RemoteFile {
                        url,
                        sha1,
                        size: None,
                    },
                    relative,
                    executable: false,
                });
            }
        }
    }
    // Fallback without sidecar sha1
    let url = format!("{}/{}", primary_repo.trim_end_matches('/'), path_str);
    Ok(FileJob {
        source: RemoteFile {
            url,
            sha1: String::new(),
            size: None,
        },
        relative,
        executable: false,
    })
}

async fn fetch_sha1_sidecar(client: &Client, url: &str) -> Option<String> {
    let bytes = get_optional_metadata(client, &format!("{url}.sha1"))
        .await
        .ok()??;
    let s = std::str::from_utf8(&bytes)
        .ok()?
        .split_whitespace()
        .next()?;
    (s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())).then(|| s.to_owned())
}

#[allow(clippy::too_many_arguments)]
fn run_processor(
    java: &Path,
    files: &Path,
    temp_root: &Path,
    installer: &Path,
    mc_jar: &Path,
    data: &BTreeMap<String, String>,
    jar_coord: &str,
    cp_coords: &[String],
    raw_args: &[String],
) -> Result<()> {
    let libs_dir = files.join("libraries");
    let main_jar = libs_dir.join(maven_coord_to_relative(jar_coord)?);
    ensure!(
        main_jar.is_file(),
        "Missing processor JAR {}.",
        main_jar.display()
    );
    let main_class = read_manifest_main_class(&main_jar)?;

    let mut cp_entries = vec![main_jar];
    for coord in cp_coords {
        let p = libs_dir.join(maven_coord_to_relative(coord)?);
        if p.is_file() {
            cp_entries.push(p);
        }
    }
    let cp = crate::offline::join_classpath(cp_entries)?;

    let mut args = Vec::with_capacity(raw_args.len());
    for raw in raw_args {
        args.push(substitute_processor_arg(
            raw, files, temp_root, installer, mc_jar, data,
        )?);
    }

    let output = Command::new(java)
        .env_remove("JAVA_TOOL_OPTIONS")
        .env_remove("_JAVA_OPTIONS")
        .env_remove("JAVA_OPTIONS")
        .arg("-cp")
        .arg(cp)
        .arg(&main_class)
        .args(&args)
        .output()
        .with_context(|| format!("Could not execute loader processor {main_class}."))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        bail!(
            "Loader processor {main_class} failed ({}):\n{}\n{}",
            output.status,
            stderr.trim(),
            stdout.trim()
        );
    }
    Ok(())
}

fn substitute_processor_arg(
    raw: &str,
    files: &Path,
    temp_root: &Path,
    installer: &Path,
    mc_jar: &Path,
    data: &BTreeMap<String, String>,
) -> Result<String> {
    if raw.starts_with('[') && raw.ends_with(']') {
        let coord = &raw[1..raw.len() - 1];
        return Ok(files
            .join("libraries")
            .join(maven_coord_to_relative(coord)?)
            .display()
            .to_string());
    }
    let mut out = raw.to_owned();
    let replacements = [
        ("{SIDE}", "client".to_owned()),
        ("{ROOT}", files.display().to_string()),
        (
            "{LIBRARY_DIR}",
            files.join("libraries").display().to_string(),
        ),
        ("{INSTALLER}", installer.display().to_string()),
        ("{MINECRAFT_JAR}", mc_jar.display().to_string()),
    ];
    for (k, v) in replacements {
        out = out.replace(k, &v);
    }
    // Expand `{KEY}` from `data` map in a single forward pass so cyclic values cannot loop.
    let mut cursor = 0;
    while let Some(rel_open) = out[cursor..].find('{') {
        let open = cursor + rel_open;
        let Some(rel_close) = out[open..].find('}') else {
            break;
        };
        let close = open + rel_close;
        let key = &out[open + 1..close];
        if let Some(val) = data.get(key) {
            let resolved = resolve_data_value(val, files, temp_root)?;
            let next_cursor = open + resolved.len();
            out.replace_range(open..=close, &resolved);
            cursor = next_cursor;
        } else {
            cursor = close + 1;
        }
    }
    Ok(out)
}

fn resolve_data_value(val: &str, files: &Path, temp_root: &Path) -> Result<String> {
    if let Some(inner) = val.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        Ok(files
            .join("libraries")
            .join(maven_coord_to_relative(inner)?)
            .display()
            .to_string())
    } else if let Some(inner) = val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Ok(inner.to_owned())
    } else if let Some(stripped) = val.strip_prefix('/') {
        let rel = Path::new(stripped);
        checked_relative(rel)?;
        Ok(temp_root.join("data").join(rel).display().to_string())
    } else {
        Ok(val.to_owned())
    }
}

fn read_manifest_main_class(jar: &Path) -> Result<String> {
    let mut archive = ZipArchive::new(fs::File::open(jar)?)?;
    let manifest_bytes = read_zip_entry(&mut archive, "META-INF/MANIFEST.MF")
        .context("Processor JAR missing META-INF/MANIFEST.MF.")?;
    let text = String::from_utf8_lossy(&manifest_bytes);
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Main-Class:") {
            let class = rest.trim();
            if !class.is_empty() {
                return Ok(class.to_owned());
            }
        }
    }
    bail!("Processor JAR {} has no Main-Class.", jar.display());
}

fn read_zip_entry(archive: &mut ZipArchive<fs::File>, name: &str) -> Result<Vec<u8>> {
    let entry = archive.by_name(name)?;
    ensure!(entry.size() <= 64 * 1024 * 1024, "ZIP entry too large.");
    let mut bytes = Vec::new();
    entry.take(64 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 64 * 1024 * 1024, "ZIP entry too large.");
    Ok(bytes)
}

fn extract_bundled_maven(archive: &mut ZipArchive<fs::File>, libraries: &Path) -> Result<()> {
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name()?.into_owned();
        if entry.is_dir() {
            continue;
        }
        let Some(rel_str) = name.strip_prefix("maven/") else {
            continue;
        };
        let rel = Path::new(rel_str);
        checked_relative(rel)?;
        let dest = libraries.join(rel);
        let expected_size = entry.size();
        if dest
            .metadata()
            .map(|m| m.is_file() && m.len() > 0 && m.len() == expected_size)
            .unwrap_or(false)
        {
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        ensure!(
            expected_size <= 64 * 1024 * 1024,
            "Bundled Maven entry too large."
        );
        let mut temp = tempfile::NamedTempFile::new_in(dest.parent().context("no parent")?)?;
        let mut buf = Vec::new();
        entry
            .by_ref()
            .take(64 * 1024 * 1024 + 1)
            .read_to_end(&mut buf)?;
        ensure!(
            buf.len() <= 64 * 1024 * 1024,
            "Bundled Maven entry too large."
        );
        temp.write_all(&buf)?;
        temp.flush()?;
        temp.persist(&dest)?;
    }
    Ok(())
}

/// Convert Maven coordinates `group:artifact:version[:classifier][@ext]` to a relative path.
pub fn maven_coord_to_relative(coord: &str) -> Result<PathBuf> {
    let (base, ext) = match coord.split_once('@') {
        Some((b, e)) => (b, e),
        None => (coord, "jar"),
    };
    ensure!(
        !ext.is_empty() && safe_segment(ext),
        "Invalid Maven extension in {coord}."
    );
    let parts: Vec<&str> = base.split(':').collect();
    let (group, artifact, version, classifier) = match parts.as_slice() {
        [g, a, v] => (*g, *a, *v, None),
        [g, a, v, c] => (*g, *a, *v, Some(*c)),
        _ => bail!("Invalid Maven coordinates: {coord}"),
    };
    let mut path = PathBuf::new();
    for seg in group.split('.') {
        ensure!(safe_segment(seg), "Invalid Maven group segment.");
        path.push(seg);
    }
    ensure!(
        safe_segment(artifact) && safe_segment(version),
        "Invalid Maven artifact/version."
    );
    path.push(artifact);
    path.push(version);
    let filename = match classifier {
        Some(c) if !c.is_empty() => {
            ensure!(safe_segment(c), "Invalid Maven classifier.");
            format!("{artifact}-{version}-{c}.{ext}")
        }
        _ => format!("{artifact}-{version}.{ext}"),
    };
    path.push(filename);
    ensure!(
        path.components().all(|c| matches!(c, Component::Normal(_))),
        "Invalid Maven relative path."
    );
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maven_coordinates_resolve_correctly() {
        assert_eq!(
            maven_coord_to_relative("net.neoforged:srgutils:1.0.0@jar").unwrap(),
            PathBuf::from("net/neoforged/srgutils/1.0.0/srgutils-1.0.0.jar")
        );
        assert_eq!(
            maven_coord_to_relative("net.minecraftforge:forge:1.21.1-52.0.38:universal").unwrap(),
            PathBuf::from(
                "net/minecraftforge/forge/1.21.1-52.0.38/forge-1.21.1-52.0.38-universal.jar"
            )
        );
    }

    #[test]
    fn neoforge_prefix_maps_mc_versions() {
        assert_eq!(neoforge_prefix_for_mc("1.21.1").as_deref(), Some("21.1."));
        assert_eq!(neoforge_prefix_for_mc("1.20.4").as_deref(), Some("20.4."));
        assert_eq!(neoforge_prefix_for_mc("1.20.1").as_deref(), Some("47.1."));
        assert_eq!(neoforge_prefix_for_mc("1.21").as_deref(), Some("21.0."));
        assert_eq!(neoforge_prefix_for_mc("1.19.4"), None);
    }

    #[test]
    fn maven_metadata_xml_parses_versions() {
        let xml = "<metadata><versioning><versions><version>21.1.1</version><version>21.1.77</version></versions></versioning></metadata>";
        assert_eq!(parse_maven_versions(xml), vec!["21.1.1", "21.1.77"]);
    }

    #[test]
    fn substitute_processor_arg_stops_cycles_and_blocks_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let mut data = BTreeMap::new();
        data.insert("A".to_owned(), "'{A}'".to_owned());
        data.insert("BAD".to_owned(), "/../../etc/passwd".to_owned());
        data.insert("OK".to_owned(), "'hello'".to_owned());
        let res = substitute_processor_arg(
            "{UNKNOWN}-{A}-{OK}",
            dir.path(),
            dir.path(),
            dir.path(),
            dir.path(),
            &data,
        )
        .unwrap();
        assert_eq!(res, "{UNKNOWN}-{A}-hello");
        assert!(resolve_data_value("/../../etc/passwd", dir.path(), dir.path()).is_err());
    }
}
