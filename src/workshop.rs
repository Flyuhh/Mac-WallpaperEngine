//! Signed-out Workshop browsing: item IDs from the public browse page, details from Steam's public endpoint.
use crate::steam::{Item, Page, Query, APP_ID};
use anyhow::Result;

pub async fn browse(http: &reqwest::Client, q: &Query) -> Result<Page> {
    let sort = match (q.text.is_empty(), q.sort.as_str()) { (false, _) => "textsearch", (_, "top") => "toprated", (_, "recent") => "mostrecent", (_, "subscribed") => "totaluniquesubscribers", _ => "trend" };
    let mut p = vec![("appid", APP_ID.to_string()), ("section", "readytouseitems".into()), ("browsesort", sort.into()), ("p", q.page.max(1).to_string())];
    if sort == "trend" { p.push(("days", "7".into())) }
    if !q.text.is_empty() { p.push(("searchtext", q.text.clone())) }
    p.extend(q.tags.iter().map(|t| ("requiredtags[]", t.clone())));
    p.extend(q.excluded.iter().map(|t| ("excludedtags[]", t.clone())));
    let html = http.get("https://steamcommunity.com/workshop/browse/").query(&p).send().await?.error_for_status()?.text().await?;
    let items = details(http, &item_ids(&html)).await?;
    Ok(Page { total: 0, items })
}

/// Only real links count: descriptions can mention other wallpapers, which are neither results nor filtered.
fn item_ids(html: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for part in html.split("href=\"https://steamcommunity.com/sharedfiles/filedetails/?id=").skip(1) {
        let id: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !id.is_empty() && !ids.contains(&id) { ids.push(id) }
    }
    ids
}

pub async fn details(http: &reqwest::Client, ids: &[String]) -> Result<Vec<Item>> {
    if ids.is_empty() { return Ok(vec![]) }
    let mut form = vec![("itemcount".to_string(), ids.len().to_string())];
    form.extend(ids.iter().enumerate().map(|(i, id)| (format!("publishedfileids[{i}]"), id.clone())));
    let v: serde_json::Value = http.post("https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/").form(&form).send().await?.error_for_status()?.json().await?;
    let num = |v: &serde_json::Value| v.as_u64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0);
    let s = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    Ok(v["response"]["publishedfiledetails"].as_array().into_iter().flatten()
        .filter(|d| d["result"] == 1 && num(&d["consumer_app_id"]) == APP_ID as u64)
        .map(|d| Item { id: s(&d["publishedfileid"]), title: s(&d["title"]), preview: s(&d["preview_url"]), description: s(&d["description"]),
            tags: d["tags"].as_array().into_iter().flatten().map(|t| s(&t["tag"])).collect(), size: num(&d["file_size"]),
            subscriptions: num(&d["lifetime_subscriptions"]), favorites: num(&d["lifetime_favorited"]), updated: num(&d["time_updated"]),
            score: 0.0, creator: s(&d["creator"]), manifest: num(&d["hcontent_file"]) }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn ids_are_unique_and_ordered() {
let link = |id: u32| format!("<a href=\"https://steamcommunity.com/sharedfiles/filedetails/?id={id}\">");
        let page = format!("see https://steamcommunity.com/sharedfiles/filedetails/?id=9 {} {} {}", link(22), link(1), link(22));
        assert_eq!(item_ids(&page), ["22", "1"]);
    }
    #[tokio::test] #[ignore = "uses the network"] async fn live_browse() {
        let http = reqwest::Client::new();
        for q in [Query { page: 1, ..Default::default() }, Query { page: 1, text: "ocean".into(), tags: vec!["Scene".into()], ..Default::default() }] {
            let p = browse(&http, &q).await.unwrap();
            println!("{} items, all with content: {}", p.items.len(), p.items.iter().all(|i| i.manifest != 0));
            assert!(!p.items.is_empty());
        }
    }
}
