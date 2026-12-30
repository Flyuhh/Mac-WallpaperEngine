//! Steam account link: QR sign-in, ownership, subscriptions and content download.
//! Passwords never pass through this app; the user approves the sign-in in the Steam mobile app.
use aes::cipher::{block_padding::Pkcs7, generic_array::GenericArray, BlockDecrypt, BlockDecryptMut, KeyInit, KeyIvInit};
use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{io::{Read, Seek, SeekFrom, Write}, path::{Component, Path, PathBuf}, sync::Arc};
use steam_vent::{Connection, ConnectionTrait, ServerList};
use steam_vent_proto::{
    content_manifest::{content_manifest_payload::FileMapping, ContentManifestMetadata, ContentManifestPayload},
    protobuf::Message,
    steammessages_clientserver_friends::{CMsgClientPersonaState, CMsgClientRequestFriendData},
    steammessages_clientserver_2::{CMsgClientGetDepotDecryptionKey, CMsgClientGetDepotDecryptionKeyResponse},
    steammessages_clientserver_appinfo::{cmsg_client_picsproduct_info_request, CMsgClientPICSProductInfoRequest, CMsgClientPICSProductInfoResponse},
    steammessages_contentsystem_steamclient::*,
    steammessages_player_steamclient::{CPlayer_GetOwnedGames_Request, CPlayer_GetPlayerLinkDetails_Request},
    steammessages_publishedfile_steamclient::*,
};

pub const APP_ID: u32 = 431960;
const AUTH: &str = "https://api.steampowered.com/IAuthenticationService";
const FLAG_DIR: u32 = 64;

#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials { pub account: String, pub refresh_token: String }

#[derive(Clone, Serialize)]
pub struct QrChallenge { pub client_id: String, pub request_id: String, pub url: String, pub interval: f64 }

pub enum Poll { Waiting { new_url: Option<String>, new_client_id: Option<String> }, Done(Credentials) }

fn text(v: &serde_json::Value, k: &str) -> String { v[k].as_str().unwrap_or_default().to_string() }

pub async fn begin_qr(http: &reqwest::Client) -> Result<QrChallenge> {
    // platform_type 1 = Steam client, the audience the content servers accept.
    let v: serde_json::Value = http.post(format!("{AUTH}/BeginAuthSessionViaQR/v1/"))
        .form(&[("device_friendly_name", "Driftpane"), ("platform_type", "1")])
        .send().await?.error_for_status()?.json().await?;
    let r = &v["response"];
    let c = QrChallenge { client_id: text(r, "client_id"), request_id: text(r, "request_id"),
        url: text(r, "challenge_url"), interval: r["interval"].as_f64().unwrap_or(5.0) };
    if c.url.is_empty() { bail!("Steam did not return a sign-in code") }
    Ok(c)
}

pub async fn poll_qr(http: &reqwest::Client, client_id: &str, request_id: &str) -> Result<Poll> {
    let resp = http.post(format!("{AUTH}/PollAuthSessionStatus/v1/"))
        .form(&[("client_id", client_id), ("request_id", request_id)]).send().await?.error_for_status()?;
    let code = resp.headers().get("x-eresult").and_then(|h| h.to_str().ok()).unwrap_or("1").to_string();
    if code != "1" { bail!("The sign-in code expired or was declined (Steam result {code})") }
    let v: serde_json::Value = resp.json().await?;
    let r = &v["response"];
    let token = text(r, "refresh_token");
    if token.is_empty() {
        let some = |k| Some(text(r, k)).filter(|s| !s.is_empty());
        return Ok(Poll::Waiting { new_url: some("new_challenge_url"), new_client_id: some("new_client_id") });
    }
    Ok(Poll::Done(Credentials { account: text(r, "account_name"), refresh_token: token }))
}

#[derive(Clone, Serialize, Default)]
pub struct Item {
    pub id: String, pub title: String, pub preview: String, pub description: String, pub tags: Vec<String>,
    pub size: u64, pub subscriptions: u64, pub favorites: u64, pub updated: u64, pub score: f32,
    /** The Steam ID of whoever made it, as text because it is too long for a JavaScript number. */ pub creator: String,
    #[serde(skip)] pub manifest: u64,
}
impl From<&PublishedFileDetails> for Item {
    fn from(d: &PublishedFileDetails) -> Self {
        let desc = if d.file_description().is_empty() { d.short_description() } else { d.file_description() };
        Item { id: d.publishedfileid().to_string(), title: d.title().into(), preview: d.preview_url().into(),
            description: desc.into(), tags: d.tags.iter().map(|t| t.tag().to_string()).collect(), size: d.file_size(),
            subscriptions: d.lifetime_subscriptions() as u64, favorites: d.lifetime_favorited() as u64,
            updated: d.time_updated() as u64, score: d.vote_data.score(), creator: d.creator().to_string(), manifest: d.hcontent_file() }
    }
}

#[derive(Clone, Deserialize, Default)]
pub struct Query { #[serde(default)] pub text: String, #[serde(default)] pub sort: String,
    #[serde(default)] pub tags: Vec<String>, #[serde(default)] pub excluded: Vec<String>, pub page: u32 }

#[derive(Serialize)]
pub struct Page { pub items: Vec<Item>, pub total: u32 }

/// Steam answers with messages about any number of people, so this waits for the right one.
async fn persona(conn: &Connection, id: u64) -> Result<String> {
    let mut news = Box::pin(conn.on::<CMsgClientPersonaState>());
    conn.send(CMsgClientRequestFriendData { persona_state_requested: Some(2), friends: vec![id], ..Default::default() }).await?;
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        while let Some(m) = news.next().await {
            if let Some(f) = m?.friends.iter().find(|f| f.friendid() == id && !f.player_name().is_empty()) { return Ok(f.player_name().to_string()) }
        }
        bail!("Steam closed the connection")
    }).await.context("Steam didn't answer")?
}

pub struct Steam { conn: Connection, http: reqwest::Client }

impl Steam {
    pub async fn connect(c: &Credentials, http: reqwest::Client) -> Result<Self> {
        let servers = ServerList::discover().await.context("Could not reach Steam")?;
        let conn = Connection::access(&servers, &c.account, &c.refresh_token).await.context("Steam rejected the saved sign-in")?;
        Ok(Self { conn, http })
    }

    pub async fn owns_engine(&self) -> Result<bool> {
        let r = self.conn.service_method(CPlayer_GetOwnedGames_Request {
            steamid: Some(self.conn.steam_id().into()), appids_filter: vec![APP_ID],
            include_played_free_games: Some(true), skip_unvetted_apps: Some(false), ..Default::default() }).await?;
        Ok(r.games.iter().any(|g| g.appid() as u32 == APP_ID))
    }

    pub async fn subscriptions(&self) -> Result<Vec<Item>> {
        let mut out = Vec::new();
        for page in 1.. {
            let r = self.conn.service_method(CPublishedFile_GetUserFiles_Request {
                steamid: Some(self.conn.steam_id().into()), appid: Some(APP_ID), page: Some(page), numperpage: Some(100),
                type_: Some("mysubscriptions".into()), return_tags: Some(true), return_vote_data: Some(true),
                return_short_description: Some(true), ..Default::default() }).await?;
            out.extend(r.publishedfiledetails.iter().map(Item::from));
            if r.publishedfiledetails.is_empty() || out.len() >= r.total() as usize { break }
        }
        Ok(out)
    }

    /// The public name of a Steam profile.
    pub async fn name(&self, id: u64) -> Result<String> {
        if let Ok(r) = self.conn.service_method(CPlayer_GetPlayerLinkDetails_Request { steamids: vec![id], ..Default::default() }).await {
            if let Some(n) = r.accounts.iter().map(|a| a.public_data.persona_name()).find(|n| !n.is_empty()) { return Ok(n.to_string()) }
        }
        persona(&self.conn, id).await
    }

    pub async fn query(&self, q: &Query) -> Result<Page> {
        let kind = match (q.text.is_empty(), q.sort.as_str()) { (false, _) => 12, (_, "top") => 0, (_, "recent") => 1, (_, "subscribed") => 9, _ => 3 };
        let r = self.conn.service_method(CPublishedFile_QueryFiles_Request {
            query_type: Some(kind), page: Some(q.page.max(1)), numperpage: Some(30), appid: Some(APP_ID), creator_appid: Some(APP_ID),
            requiredtags: q.tags.clone(), excludedtags: q.excluded.clone(), match_all_tags: Some(true),
            search_text: Some(q.text.clone()), days: Some(7), filetype: Some(0), return_vote_data: Some(true), return_tags: Some(true),
            return_short_description: Some(true), return_details: Some(true), ..Default::default() }).await?;
        Ok(Page { total: r.total(), items: r.publishedfiledetails.iter().filter(|d| d.result() == 1).map(Item::from).collect() })
    }

    pub async fn set_subscribed(&self, id: u64, on: bool) -> Result<()> {
        if on {
            self.conn.service_method(CPublishedFile_Subscribe_Request { publishedfileid: Some(id), list_type: Some(1), appid: Some(APP_ID as i32), notify_client: Some(true), ..Default::default() }).await?;
        } else {
            self.conn.service_method(CPublishedFile_Unsubscribe_Request { publishedfileid: Some(id), list_type: Some(1), appid: Some(APP_ID as i32), notify_client: Some(true), ..Default::default() }).await?;
        }
        Ok(())
    }

    /// Fetches the engine's shared `assets` folder from the user's own copy into `dest`.
    pub async fn engine_assets(&self, dest: &Path, progress: impl Fn(u64, u64)) -> Result<()> {
        let r: CMsgClientPICSProductInfoResponse = self.conn.job(CMsgClientPICSProductInfoRequest {
            apps: vec![cmsg_client_picsproduct_info_request::AppInfo { appid: Some(APP_ID), ..Default::default() }], meta_data_only: Some(false), ..Default::default() }).await?;
        let info = r.apps.first().context("Steam returned no information about Wallpaper Engine")?;
        let depots = depots(&String::from_utf8_lossy(info.buffer()));
        if depots.is_empty() { bail!("Steam listed no files for Wallpaper Engine") }
        let mut last = anyhow!("The engine files have no assets folder");
        for (depot, manifest) in depots {
            match self.download(depot, manifest, dest, Some("assets/"), &progress).await { Ok(()) => return Ok(()), Err(e) => last = e }
        }
        Err(last)
    }

    /// Downloads content into `dest`, which only appears once every file has been verified.
    pub async fn download(&self, depot: u32, manifest: u64, dest: &Path, only: Option<&str>, progress: impl Fn(u64, u64)) -> Result<()> {
        let key = self.conn.job::<_, CMsgClientGetDepotDecryptionKeyResponse>(CMsgClientGetDepotDecryptionKey {
            depot_id: Some(depot), app_id: Some(APP_ID), ..Default::default() }).await?;
        if key.eresult() != 1 { bail!("Steam refused the download. This account needs to own Wallpaper Engine (result {})", key.eresult()) }
        let key: Arc<[u8; 32]> = Arc::new(key.depot_encryption_key().try_into().map_err(|_| anyhow!("Unexpected depot key length"))?);
        let code = self.conn.service_method(CContentServerDirectory_GetManifestRequestCode_Request {
            app_id: Some(APP_ID), depot_id: Some(depot), manifest_id: Some(manifest), app_branch: Some("public".into()), ..Default::default() }).await?.manifest_request_code();
        let servers = self.conn.service_method(CContentServerDirectory_GetServersForSteamPipe_Request {
            cell_id: Some(self.conn.cell_id()), max_servers: Some(20), ..Default::default() }).await?;
        let hosts: Arc<Vec<String>> = Arc::new(servers.servers.iter()
            .filter(|s| matches!(s.type_(), "SteamCache" | "CDN") && !s.steam_china_only() && !s.use_as_proxy()
                && (s.allowed_app_ids.is_empty() || s.allowed_app_ids.contains(&APP_ID)))
            .map(|s| if s.vhost().is_empty() { s.host() } else { s.vhost() }.to_string()).collect());
        if hosts.is_empty() { bail!("Steam offered no download servers") }

        let suffix = if code == 0 { String::new() } else { format!("/{code}") };
        let raw = fetch(&self.http, &hosts, &format!("depot/{depot}/manifest/{manifest}/5{suffix}")).await?;
        let mut files = parse_manifest(&unzip(&raw)?, &key)?;
        if let Some(prefix) = only { files.retain(|f| f.filename().replace('\\', "/").to_lowercase().starts_with(prefix)) }
        if files.is_empty() { bail!("Steam listed no matching files") }
        let total: u64 = files.iter().map(|f| f.size()).sum();
        let tmp = dest.with_extension("partial");
        if tmp.exists() { std::fs::remove_dir_all(&tmp)?; }
        std::fs::create_dir_all(&tmp)?;
        let mut done = 0u64;
        for f in &files {
            let path = safe_join(&tmp, f.filename())?;
            if f.flags() & FLAG_DIR != 0 { std::fs::create_dir_all(&path)?; continue }
            if !f.linktarget().is_empty() { continue }
            if let Some(p) = path.parent() { std::fs::create_dir_all(p)?; }
            let mut out = std::fs::OpenOptions::new().create(true).truncate(true).read(true).write(true).open(&path)?;
            out.set_len(f.size())?;
            let chunks: Vec<_> = f.chunks.iter().map(|c| (hex(c.sha()), c.offset(), c.cb_original() as usize)).collect();
            let mut jobs = stream::iter(chunks.into_iter().map(|(sha, offset, want)| {
                let (http, hosts, key) = (self.http.clone(), hosts.clone(), key.clone());
                async move {
                    let raw = fetch(&http, &hosts, &format!("depot/{depot}/chunk/{sha}")).await?;
                    let data = tokio::task::spawn_blocking(move || decompress(&decrypt(&raw, &key)?)).await??;
                    if data.len() != want { bail!("A downloaded chunk had the wrong size") }
                    anyhow::Ok((offset, data))
                }
            })).buffer_unordered(8);
            while let Some(r) = jobs.next().await {
                let (offset, data) = r?;
                out.seek(SeekFrom::Start(offset))?;
                out.write_all(&data)?;
                done += data.len() as u64;
                progress(done, total);
            }
            if f.size() > 0 && !f.sha_content().is_empty() {
                out.seek(SeekFrom::Start(0))?;
                let mut h = Sha1::new();
                std::io::copy(&mut out, &mut h)?;
                if h.finalize().as_slice() != f.sha_content() { bail!("{} failed verification", f.filename()) }
            }
        }
        if dest.exists() { std::fs::remove_dir_all(dest)?; }
        std::fs::rename(&tmp, dest)?;
        Ok(())
    }
}

/// Reads `depots.<id>.manifests.public.gid` from Steam's text app info, skipping non-Windows depots.
fn depots(text: &str) -> Vec<(u32, u64)> {
    let (mut path, mut found, mut other): (Vec<String>, Vec<(u32, u64)>, Vec<u32>) = Default::default();
    let mut key: Option<String> = None;
    let mut it = text.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                let mut s = String::new();
                while let Some(c) = it.next() { match c { '\\' => s.extend(it.next()), '"' => break, c => s.push(c) } }
                let Some(k) = key.take() else { key = Some(s); continue };
                let p: Vec<&str> = path.iter().map(String::as_str).collect();
                match (p.as_slice(), k.as_str()) {
                    ([_, "depots", id, "manifests", "public"], "gid") => if let (Ok(d), Ok(g)) = (id.parse(), s.parse()) { found.push((d, g)) },
                    ([_, "depots", id, "manifests"], "public") => if let (Ok(d), Ok(g)) = (id.parse(), s.parse()) { found.push((d, g)) },
                    ([_, "depots", id, "config"], "oslist") if !s.contains("windows") => other.extend(id.parse::<u32>()),
                    _ => {}
                }
            }
            '{' => path.push(key.take().unwrap_or_default()),
            '}' => { path.pop(); }
            _ => {}
        }
    }
    found.retain(|(d, _)| !other.contains(d));
    found
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

async fn fetch(http: &reqwest::Client, hosts: &[String], path: &str) -> Result<Vec<u8>> {
    let mut last = anyhow!("no servers");
    for h in hosts.iter().take(5) {
        match http.get(format!("https://{h}/{path}")).send().await.and_then(|r| r.error_for_status()) {
            Ok(r) => match r.bytes().await { Ok(b) => return Ok(b.to_vec()), Err(e) => last = e.without_url().into() },
            Err(e) => last = e.without_url().into(),
        }
    }
    Err(last.context("Download server error"))
}

fn unzip(raw: &[u8]) -> Result<Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(raw))?;
    let mut out = Vec::new();
    z.by_index(0)?.read_to_end(&mut out)?;
    Ok(out)
}

/// Steam's scheme: the first block is the IV (ECB), the rest is CBC with PKCS#7 padding.
fn decrypt(data: &[u8], key: &[u8; 32]) -> Result<Vec<u8>> {
    if data.len() < 32 || data.len() % 16 != 0 { bail!("Encrypted data is malformed") }
    let mut iv = GenericArray::clone_from_slice(&data[..16]);
    aes::Aes256::new(key.into()).decrypt_block(&mut iv);
    cbc::Decryptor::<aes::Aes256>::new(key.into(), &iv).decrypt_padded_vec_mut::<Pkcs7>(&data[16..]).map_err(|_| anyhow!("Could not decrypt content"))
}

fn decompress(d: &[u8]) -> Result<Vec<u8>> {
    if d.starts_with(b"VSZa") && d.len() > 23 {
        Ok(zstd::stream::decode_all(&d[8..d.len() - 15])?)
    } else if d.starts_with(b"VZa") && d.len() > 22 {
        let size = u32::from_le_bytes(d[d.len() - 6..d.len() - 2].try_into()?) as u64;
        let opts = lzma_rs::decompress::Options { unpacked_size: lzma_rs::decompress::UnpackedSize::UseProvided(Some(size)), ..Default::default() };
        let mut out = Vec::with_capacity(size as usize);
        lzma_rs::lzma_decompress_with_options(&mut &d[7..d.len() - 10], &mut out, &opts).map_err(|e| anyhow!("LZMA: {e:?}"))?;
        Ok(out)
    } else { unzip(d) }
}

fn parse_manifest(mut b: &[u8], key: &[u8; 32]) -> Result<Vec<FileMapping>> {
    let (mut payload, mut meta) = (None, ContentManifestMetadata::new());
    while b.len() >= 8 {
        let magic = u32::from_le_bytes(b[..4].try_into()?);
        let len = u32::from_le_bytes(b[4..8].try_into()?) as usize;
        if magic == 0x32C4_15AB { break }
        let body = b.get(8..8 + len).context("Manifest is truncated")?;
        match magic { 0x71F6_17D0 => payload = Some(ContentManifestPayload::parse_from_bytes(body)?),
            0x1F48_12BE => meta = ContentManifestMetadata::parse_from_bytes(body)?, _ => {} }
        b = &b[8 + len..];
    }
    let mut files = payload.context("Manifest has no file list")?.mappings;
    if meta.filenames_encrypted() {
        for f in &mut files {
            let enc: String = f.filename().chars().filter(|c| !c.is_whitespace()).collect();
            let name = decrypt(&STANDARD.decode(enc)?, key)?;
            f.set_filename(String::from_utf8_lossy(&name).trim_end_matches('\0').to_string());
        }
    }
    Ok(files)
}

/// Workshop content is untrusted, so names must stay inside the item's own folder.
pub fn safe_join(root: &Path, name: &str) -> Result<PathBuf> {
    let rel = PathBuf::from(name.replace('\\', "/"));
    if !rel.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) { bail!("Unsafe file path in package: {name}") }
    Ok(root.join(rel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::{BlockEncrypt, BlockEncryptMut};
    #[test] fn decrypts_steam_layout() {
        let (key, iv) = ([7u8; 32], [9u8; 16]);
        let mut head = GenericArray::clone_from_slice(&iv);
        aes::Aes256::new(&key.into()).encrypt_block(&mut head);
        let mut data = head.to_vec();
        data.extend(cbc::Encryptor::<aes::Aes256>::new(&key.into(), &iv.into()).encrypt_padded_vec_mut::<Pkcs7>(b"hello wallpaper"));
        assert_eq!(decrypt(&data, &key).unwrap(), b"hello wallpaper");
    }
    #[test] fn rejects_escaping_paths() {
        let r = Path::new("/x");
        assert!(safe_join(r, "..\\..\\a").is_err() && safe_join(r, "/etc/a").is_err());
        assert_eq!(safe_join(r, "materials\\a.tex").unwrap(), Path::new("/x/materials/a.tex"));
    }
    #[test] fn finds_windows_depots() {
        let t = r#""appinfo" { "depots" { "11" { "manifests" { "public" { "gid" "5" "size" "9" } } } "12" { "config" { "oslist" "linux" } "manifests" { "public" { "gid" "6" } } } "branches" { "public" { "buildid" "1" } } } }"#;
        assert_eq!(depots(t), [(11, 5)]);
    }
    #[test] fn unpacks_zstd_chunk() {
        let mut d = b"VSZa\0\0\0\0".to_vec();
        d.extend(zstd::stream::encode_all(&b"pixels"[..], 3).unwrap());
        d.extend([0u8; 15]);
        assert_eq!(decompress(&d).unwrap(), b"pixels");
    }
}
