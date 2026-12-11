//! Parser for the new pathofexile2.com community site.
//!
//! The site is a client-side Vue app backed by an internal JSON API. Post
//! bodies are ProseMirror/TipTap documents instead of HTML, so they need a
//! small renderer of their own.

use crate::post::PostDetails;
use crate::{NewsThreadInfo, Subforum, WebsiteLanguage};
use chrono::{DateTime, FixedOffset, Utc};
use serde::Deserialize;
use serde_json::Value;

const API_BASE: &str = "https://pathofexile2.com/internal-api/community";
const WEB_BASE: &str = "https://pathofexile2.com/community/post";
/// Page size used by the pathofexile2.com community API.
const POSTS_PER_PAGE: usize = 40;

/// Fetches the newest posts for a single tag (`announcement`, `patch-notes`).
pub async fn fetch_posts(
    tag: &str,
    subforum: Subforum,
) -> Result<Vec<NewsThreadInfo>, reqwest::Error> {
    let url = format!("{API_BASE}/posts?limit={POSTS_PER_PAGE}&offset=0&sort=new&tags%5B%5D={tag}");
    let response: PostsResponse = get_json(&url).await?;

    Ok(response
        .data
        .into_iter()
        .map(|post| NewsThreadInfo {
            url: format!("{WEB_BASE}/{}", post.id),
            posted_date: post.create_time.with_timezone(&Utc),
            title: post.title,
            author: post.author.map(|author| author.name),
            lang: WebsiteLanguage::En,
            subforum,
        })
        .collect())
}

/// Fetches a single PoE2 post and converts its body to Discord-friendly
/// Markdown.
pub async fn get_post_details(post_id: &str) -> Result<Option<PostDetails>, reqwest::Error> {
    let url = format!("{API_BASE}/posts/{post_id}");
    let response: PostResponse = get_json(&url).await?;

    let Some(content) = response.data.content else {
        return Ok(None);
    };

    let markdown = prosemirror_to_markdown(&content);
    if markdown.trim().is_empty() {
        return Ok(None);
    }

    Ok(Some(PostDetails {
        content: markdown,
        image_src: first_image_src(&content),
    }))
}

async fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, reqwest::Error> {
    http::client()
        .get(url)
        .header("Accept", "application/json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
}

#[derive(Debug, Deserialize)]
struct PostsResponse {
    #[serde(default)]
    data: Vec<PostSummary>,
}

#[derive(Debug, Deserialize)]
struct PostSummary {
    id: i64,
    title: String,
    #[serde(rename = "createTime")]
    create_time: DateTime<FixedOffset>,
    author: Option<Author>,
}

#[derive(Debug, Deserialize)]
struct Author {
    name: String,
}

#[derive(Debug, Deserialize)]
struct PostResponse {
    data: PostData,
}

#[derive(Debug, Deserialize)]
struct PostData {
    content: Option<Node>,
}

#[derive(Debug, Deserialize, Default)]
pub struct Node {
    #[serde(rename = "type", default)]
    node_type: String,
    #[serde(default)]
    attrs: Value,
    #[serde(default)]
    content: Vec<Node>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    marks: Vec<Mark>,
}

#[derive(Debug, Deserialize, Default)]
struct Mark {
    #[serde(rename = "type", default)]
    mark_type: String,
    #[serde(default)]
    attrs: Value,
}

fn attr_str<'a>(attrs: &'a Value, key: &str) -> Option<&'a str> {
    attrs.get(key).and_then(Value::as_str)
}

fn attr_i64(attrs: &Value, key: &str) -> Option<i64> {
    attrs.get(key).and_then(Value::as_i64)
}

/// Converts a ProseMirror document to Markdown suitable for a Discord embed.
pub fn prosemirror_to_markdown(doc: &Node) -> String {
    let mut out = String::new();
    render_block(doc, &mut out, 0);
    normalize(&out)
}

fn render_block(node: &Node, out: &mut String, depth: usize) {
    match node.node_type.as_str() {
        "doc" => {
            for child in &node.content {
                render_block(child, out, depth);
            }
        }
        "paragraph" => {
            let text = inline_text(node);
            if !text.trim().is_empty() {
                push_indented(out, text.trim_end(), depth);
                out.push('\n');
            }
        }
        "heading" => {
            let level = attr_i64(&node.attrs, "level").unwrap_or(2).clamp(1, 6);
            let text = inline_text(node);
            if !text.trim().is_empty() {
                out.push_str(&"#".repeat(level as usize));
                out.push(' ');
                out.push_str(text.trim());
                out.push_str("\n\n");
            }
        }
        "hardBreak" => out.push('\n'),
        "bulletList" => render_list(node, out, false, depth),
        "orderedList" => render_list(node, out, true, depth),
        "taskList" => render_list(node, out, false, depth),
        "blockquote" => {
            let mut inner = String::new();
            for child in &node.content {
                render_block(child, &mut inner, 0);
            }
            for line in inner.trim().lines() {
                out.push_str("> ");
                out.push_str(line);
                out.push('\n');
            }
            out.push('\n');
        }
        "codeBlock" => {
            let language = attr_str(&node.attrs, "language").unwrap_or_default();
            out.push_str("```");
            out.push_str(language);
            out.push('\n');
            out.push_str(&collect_text(node));
            out.push_str("\n```\n\n");
        }
        "horizontalRule" => out.push_str("---\n\n"),
        "image" => {
            if let Some(image) = image_markdown(node) {
                out.push_str(&image);
                out.push_str("\n\n");
            }
        }
        "datetime" => {
            if let Some(timestamp) = datetime_markdown(node) {
                out.push_str(&timestamp);
                out.push_str("\n\n");
            }
        }
        "spoiler" => {
            let mut inner = String::new();
            for child in &node.content {
                render_block(child, &mut inner, 0);
            }
            let inner = inner.trim();
            if !inner.is_empty() {
                out.push_str("||");
                out.push_str(inner);
                out.push_str("||\n\n");
            }
        }
        "table" => render_table(node, out),
        "youtube" | "youtubeVideo" => {
            if let Some(src) = attr_str(&node.attrs, "src") {
                out.push_str(src);
                out.push_str("\n\n");
            }
        }
        _ => {
            for child in &node.content {
                render_block(child, out, depth);
            }
        }
    }
}

fn render_list(node: &Node, out: &mut String, ordered: bool, depth: usize) {
    for (index, item) in node.content.iter().enumerate() {
        match item.node_type.as_str() {
            "listItem" | "taskItem" => {
                let marker = if ordered {
                    format!("{}. ", index + 1)
                } else if item.node_type == "taskItem" {
                    let checked = item
                        .attrs
                        .get("checked")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    format!("[{}] ", if checked { "x" } else { " " })
                } else {
                    "- ".to_string()
                };
                render_list_item(item, &marker, out, depth);
            }
            _ => render_block(item, out, depth),
        }
    }
    if depth == 0 {
        out.push('\n');
    }
}

fn render_list_item(item: &Node, marker: &str, out: &mut String, depth: usize) {
    let indent = "  ".repeat(depth);
    let mut wrote_marker = false;

    for child in &item.content {
        match child.node_type.as_str() {
            "paragraph" => {
                let text = inline_text(child);
                if text.trim().is_empty() && wrote_marker {
                    continue;
                }
                if !wrote_marker {
                    out.push_str(&indent);
                    out.push_str(marker);
                    wrote_marker = true;
                } else {
                    out.push_str(&indent);
                    out.push_str("  ");
                }
                let mut lines = text.trim_end().lines();
                if let Some(first) = lines.next() {
                    out.push_str(first);
                }
                for line in lines {
                    out.push('\n');
                    out.push_str(&indent);
                    out.push_str("  ");
                    out.push_str(line);
                }
                out.push('\n');
            }
            "bulletList" => render_list(child, out, false, depth + 1),
            "orderedList" => render_list(child, out, true, depth + 1),
            "taskList" => render_list(child, out, false, depth + 1),
            _ => render_block(child, out, depth + 1),
        }
    }

    if !wrote_marker {
        out.push_str(&indent);
        out.push_str(marker);
        out.push('\n');
    }
}

fn render_table(node: &Node, out: &mut String) {
    let rows = node
        .content
        .iter()
        .filter(|child| child.node_type == "tableRow")
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return;
    }

    for (index, row) in rows.iter().enumerate() {
        out.push('|');
        for cell in &row.content {
            out.push(' ');
            out.push_str(inline_text(cell).replace('\n', " ").trim());
            out.push_str(" |");
        }
        out.push('\n');

        if index == 0 {
            out.push('|');
            for _ in &row.content {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out.push('\n');
}

fn inline_text(node: &Node) -> String {
    match node.node_type.as_str() {
        "text" => render_marks(node.text.as_deref().unwrap_or_default(), &node.marks),
        "hardBreak" => "\n".to_string(),
        "image" => image_markdown(node).unwrap_or_default(),
        "datetime" => datetime_markdown(node).unwrap_or_default(),
        "mention" => {
            let label = attr_str(&node.attrs, "label")
                .or_else(|| attr_str(&node.attrs, "id"))
                .unwrap_or_default();
            if label.is_empty() {
                String::new()
            } else {
                format!("@{label}")
            }
        }
        _ => node.content.iter().map(inline_text).collect(),
    }
}

fn render_marks(text: &str, marks: &[Mark]) -> String {
    if text.is_empty() {
        return String::new();
    }

    let mut rendered = text.to_string();
    for mark in marks {
        rendered = match mark.mark_type.as_str() {
            "bold" => format!("**{rendered}**"),
            "italic" => format!("*{rendered}*"),
            "underline" => format!("__{rendered}__"),
            "strike" => format!("~~{rendered}~~"),
            "code" => format!("`{rendered}`"),
            // Discord has no highlight/subscript/superscript markdown.
            _ => rendered,
        };
    }

    for mark in marks {
        if mark.mark_type != "link" {
            continue;
        }
        if let Some(href) = attr_str(&mark.attrs, "href").map(str::trim)
            && is_safe_href(href)
        {
            rendered = format!("[{rendered}]({href})");
        }
    }

    rendered
}

fn image_markdown(node: &Node) -> Option<String> {
    let src = attr_str(&node.attrs, "src")?.trim();
    if src.is_empty() || !is_safe_image_src(src) {
        return None;
    }
    let alt = attr_str(&node.attrs, "alt").unwrap_or("Image");
    Some(format!("[Image {alt}]({src})"))
}

fn datetime_markdown(node: &Node) -> Option<String> {
    let date = attr_str(&node.attrs, "date")?;
    let parsed = DateTime::parse_from_rfc3339(date).ok()?;
    // Discord renders this in the reader's local timezone.
    Some(format!("<t:{}:f>", parsed.timestamp()))
}

fn collect_text(node: &Node) -> String {
    match node.node_type.as_str() {
        "text" => node.text.clone().unwrap_or_default(),
        "hardBreak" => "\n".to_string(),
        _ => node.content.iter().map(collect_text).collect(),
    }
}

fn first_image_src(node: &Node) -> Option<String> {
    if node.node_type == "image"
        && let Some(src) = attr_str(&node.attrs, "src").map(str::trim)
        && !src.is_empty()
        && is_safe_image_src(src)
    {
        return Some(src.to_string());
    }

    node.content.iter().find_map(first_image_src)
}

fn is_safe_href(href: &str) -> bool {
    href.starts_with("https://")
        || href.starts_with("http://")
        || href.starts_with("mailto:")
        || href.starts_with('/')
        || href.starts_with('#')
}

fn is_safe_image_src(src: &str) -> bool {
    src.starts_with("https://")
        || src.starts_with("http://")
        || src.starts_with("//")
        || src.starts_with('/')
}

fn push_indented(out: &mut String, text: &str, depth: usize) {
    let indent = "  ".repeat(depth);
    let mut lines = text.lines();
    if let Some(first) = lines.next() {
        out.push_str(&indent);
        out.push_str(first);
    }
    for line in lines {
        out.push('\n');
        out.push_str(&indent);
        out.push_str(line);
    }
}

fn normalize(input: &str) -> String {
    let mut out = String::new();
    let mut blank_lines = 0;

    for line in input.lines() {
        if line.trim().is_empty() {
            blank_lines += 1;
        } else {
            blank_lines = 0;
        }
        if blank_lines <= 1 {
            out.push_str(line);
            out.push('\n');
        }
    }

    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(value: Value) -> Node {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn renders_basic_document() {
        let doc = node(serde_json::json!({
            "type": "doc",
            "content": [
                {
                    "type": "heading",
                    "attrs": { "level": 2 },
                    "content": [
                        { "type": "text", "text": "Changes", "marks": [{ "type": "bold" }] }
                    ]
                },
                {
                    "type": "paragraph",
                    "content": [
                        { "type": "text", "text": "Alpha & " },
                        { "type": "text", "text": "beta", "marks": [{ "type": "italic" }] },
                        { "type": "hardBreak" },
                        { "type": "text", "text": "link", "marks": [{ "type": "link", "attrs": { "href": "https://example.com" } }] }
                    ]
                },
                {
                    "type": "bulletList",
                    "content": [
                        {
                            "type": "listItem",
                            "content": [
                                { "type": "paragraph", "content": [{ "type": "text", "text": "One" }] }
                            ]
                        }
                    ]
                }
            ]
        }));

        let markdown = prosemirror_to_markdown(&doc);
        assert!(markdown.contains("## **Changes**"));
        assert!(markdown.contains("Alpha & *beta*"));
        assert!(markdown.contains("[link](https://example.com)"));
        assert!(markdown.contains("- One"));
    }

    #[test]
    fn trims_image_sources_and_finds_first_image() {
        let doc = node(serde_json::json!({
            "type": "doc",
            "content": [
                {
                    "type": "paragraph",
                    "content": [
                        { "type": "image", "attrs": { "src": " https://web.poecdn.com/a.png ", "alt": null } }
                    ]
                }
            ]
        }));

        assert_eq!(
            first_image_src(&doc).as_deref(),
            Some("https://web.poecdn.com/a.png")
        );
        assert!(
            prosemirror_to_markdown(&doc).contains("[Image Image](https://web.poecdn.com/a.png)")
        );
    }

    #[test]
    fn drops_unsafe_links() {
        let doc = node(serde_json::json!({
            "type": "doc",
            "content": [
                {
                    "type": "paragraph",
                    "content": [
                        { "type": "text", "text": "click", "marks": [{ "type": "link", "attrs": { "href": "javascript:alert(1)" } }] }
                    ]
                }
            ]
        }));

        assert_eq!(prosemirror_to_markdown(&doc), "click");
    }

    #[test]
    fn renders_datetime_as_discord_timestamp() {
        let doc = node(serde_json::json!({
            "type": "doc",
            "content": [
                {
                    "type": "paragraph",
                    "content": [
                        { "type": "datetime", "attrs": { "date": "2026-12-11T19:00:00Z" } }
                    ]
                }
            ]
        }));

        assert_eq!(prosemirror_to_markdown(&doc), "<t:1797015600:f>");
    }

    #[test]
    fn parses_post_list_response() {
        let response: PostsResponse = serde_json::from_str(
            r#"{
                "data": [
                    {
                        "id": 683,
                        "title": "Content Update 1.0.0",
                        "createTime": "2026-12-08T01:14:23+00:00",
                        "author": { "name": "Stacey_GGG#0000" }
                    }
                ],
                "meta": { "pagination": { "total": 1 } }
            }"#,
        )
        .unwrap();

        assert_eq!(response.data.len(), 1);
        assert_eq!(response.data[0].id, 683);
        assert_eq!(
            response.data[0].create_time.to_utc().to_rfc3339(),
            "2026-12-08T01:14:23+00:00"
        );
    }
}
