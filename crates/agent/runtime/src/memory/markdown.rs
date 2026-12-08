use super::{MemoryTopic, MemoryWiki, invalid, scan::ScanProgress, valid_topic_id};
use agentelier_agent_records::{read_record, temporary_record, temporary_write};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fmt::Write as _,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const INDEX: &str = "_index.md";
const SCAN: &str = "scan.json";
const METADATA: &str = "<!-- agentelier-memory ";

#[derive(Deserialize, Serialize)]
struct Index {
    revision: Uuid,
    topics: Vec<String>,
    #[serde(default)]
    has_scan: bool,
}

pub(super) fn read(root: &Path) -> io::Result<(MemoryWiki, Option<ScanProgress>)> {
    let index = match fs::read_to_string(root.join(INDEX)) {
        Ok(index) => index,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((MemoryWiki::default(), None));
        }
        Err(error) => return Err(error),
    };
    let index: Index = metadata(&index)?;
    let directory = revision_directory(root, index.revision);
    let mut wiki = MemoryWiki {
        revision: Some(index.revision),
        ..Default::default()
    };
    for id in index.topics {
        if !valid_topic_id(&id) || wiki.topics.contains_key(&id) {
            return Err(invalid(format!("记忆索引含无效主题 {id}")));
        }
        let page = fs::read_to_string(directory.join(topic_filename(&id)))?;
        let topic: MemoryTopic = metadata(&page)?;
        wiki.topics.insert(id, topic);
    }
    wiki.validate()?;
    let scan = index
        .has_scan
        .then(|| read_record(&directory.join(SCAN)))
        .transpose()?;
    Ok((wiki, scan))
}

pub(super) fn publish(
    root: &Path,
    wiki: &MemoryWiki,
    previous: Option<Uuid>,
    scan: &ScanProgress,
) -> io::Result<()> {
    let revision = wiki
        .revision
        .unwrap_or_else(|| panic!("Publication must have an ID"));
    let directory = revision_directory(root, revision);
    fs::create_dir_all(root.join("revisions"))?;
    fs::create_dir(&directory)?;
    let result = (|| {
        temporary_record(&directory, scan)?.persist(directory.join(SCAN))?;
        publish_index(root, &directory, wiki, revision)
    })();
    if let Err(error) = result {
        clean(&directory);
        return Err(error);
    }
    if let Some(previous) = previous {
        clean(&revision_directory(root, previous));
    }
    Ok(())
}

fn publish_index(
    root: &Path,
    directory: &Path,
    wiki: &MemoryWiki,
    revision: Uuid,
) -> io::Result<()> {
    let mut index = with_metadata(
        &Index {
            revision,
            topics: wiki.topics.keys().cloned().collect(),
            has_scan: true,
        },
        "# 长期记忆",
    )?;
    for (id, topic) in &wiki.topics {
        let filename = topic_filename(id);
        let mut page = with_metadata(topic, &format!("# {}", label(&topic.title)))?;
        line(&mut page, format_args!("{}\n", label(&topic.summary)));
        for link in &topic.links {
            line(
                &mut page,
                format_args!(
                    "- [{}]({})",
                    label(&wiki.topics[link].title),
                    topic_filename(link)
                ),
            );
        }
        for entry in topic.entries.values() {
            let content = &entry.content;
            line(
                &mut page,
                format_args!(
                    "\n## {}\n\n{}\n\n适用情境：{}",
                    label(&content.title),
                    content.body,
                    content.situation
                ),
            );
        }
        temporary_write(directory, |file| file.write_all(page.as_bytes()))?
            .persist(directory.join(&filename))?;
        line(
            &mut index,
            format_args!(
                "- [{}](revisions/{revision}/{filename}) — {}",
                label(&topic.title),
                label(&topic.summary)
            ),
        );
    }
    // The index is the only file replaced in place. Its links always target one complete revision.
    temporary_write(root, |file| file.write_all(index.as_bytes()))?.persist(root.join(INDEX))?;
    Ok(())
}

fn revision_directory(root: &Path, revision: Uuid) -> PathBuf {
    root.join("revisions").join(revision.to_string())
}

fn topic_filename(id: &str) -> String {
    format!("topic-{id}.md")
}

fn with_metadata(value: &impl Serialize, heading: &str) -> io::Result<String> {
    let json = serde_json::to_string(value)?.replace("--", "\\u002d\\u002d");
    Ok(format!("{METADATA}{json} -->\n\n{heading}\n\n"))
}

fn metadata<T: DeserializeOwned>(markdown: &str) -> io::Result<T> {
    let payload = markdown
        .lines()
        .next()
        .and_then(|line| line.strip_prefix(METADATA))
        .and_then(|line| line.strip_suffix(" -->"))
        .ok_or_else(|| invalid("记忆 Markdown 缺少发布元数据"))?;
    serde_json::from_str(payload).map_err(Into::into)
}

fn label(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

fn line(output: &mut String, args: std::fmt::Arguments<'_>) {
    writeln!(output, "{args}")
        .unwrap_or_else(|_| panic!("Writing Markdown to a String cannot fail"));
}

fn clean(directory: &Path) {
    if let Err(error) = fs::remove_dir_all(directory) {
        tracing::warn!(path = %directory.display(), %error, "清理未引用的记忆版本目录失败");
    }
}
