use std::{
    borrow::Cow,
    collections::HashMap,
    fmt, fs,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};
use yaml_rust2::{Yaml, YamlLoader};

pub(crate) mod library;
pub(crate) mod references;

const INSTRUCTIONS_FILE: &str = "SKILL.md";
const INVOCATION_POLICY: &str = "agents/openai.yaml";
const BUILTINS: &[(&str, &str)] = &[
    ("skill-creator", include_str!("skills/skill-creator.md")),
    ("sticker-creator", include_str!("skills/sticker-creator.md")),
];

fn builtin_instructions(name: &str) -> Option<&'static str> {
    BUILTINS
        .iter()
        .find_map(|&(key, instructions)| (key == name).then_some(instructions))
}

pub fn is_skill_name_character(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '-' | '_')
}

#[derive(Debug)]
pub struct SkillEntry {
    pub directory: PathBuf,
    pub name: Option<String>,
    pub description: Option<String>,
    pub diagnostics: Vec<SkillDiagnostic>,
    invocation: Invocation,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Invocation {
    #[default]
    Automatic,
    ExplicitOnly,
}

impl SkillEntry {
    pub fn display_name(&self) -> Cow<'_, str> {
        if let Some(name) = &self.name {
            return Cow::Borrowed(name);
        }
        self.directory
            .file_name()
            .unwrap_or_else(|| panic!("Skill directory has no name: {}", self.directory.display()))
            .to_string_lossy()
    }

    fn skill(&self) -> Option<Skill<'_>> {
        if !self.diagnostics.is_empty() {
            return None;
        }
        let (Some(name), Some(description)) = (&self.name, &self.description) else {
            panic!("Skill metadata is incomplete: {}", self.directory.display());
        };
        Some(Skill {
            name,
            description,
            directory: &self.directory,
            invocation: self.invocation,
        })
    }
}

#[derive(Debug)]
pub struct Skill<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub directory: &'a Path,
    invocation: Invocation,
}

impl Skill<'_> {
    pub fn instructions_path(&self) -> PathBuf {
        self.directory.join(INSTRUCTIONS_FILE)
    }

    pub(crate) fn read_instructions(&self) -> io::Result<String> {
        fs::read_to_string(self.instructions_path())
    }
}

#[derive(Debug)]
pub enum SkillDiagnostic {
    MissingInstructions,
    UnreadableInstructions(io::Error),
    MissingFrontMatter,
    UnclosedFrontMatter,
    InvalidYaml(String),
    InvalidMapping,
    MissingName,
    InvalidName,
    InvalidNameCharacters,
    MissingDescription,
    InvalidDescription,
    InvalidInvocationPolicy(String),
    DuplicateName,
    ReservedName,
}

impl fmt::Display for SkillDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingInstructions => f.write_str("目录缺少 SKILL.md"),
            Self::UnreadableInstructions(error) => write!(f, "无法读取 SKILL.md：{error}"),
            Self::MissingFrontMatter => f.write_str("SKILL.md 开头缺少 YAML 元数据"),
            Self::UnclosedFrontMatter => f.write_str("SKILL.md 的 YAML 元数据缺少结束分隔符"),
            Self::InvalidYaml(error) => write!(f, "SKILL.md 的 YAML 元数据格式错误：{error}"),
            Self::InvalidMapping => f.write_str("SKILL.md 的 YAML 元数据必须是一组键值对"),
            Self::MissingName => f.write_str("SKILL.md 缺少名称（name）"),
            Self::InvalidName => f.write_str("SKILL.md 的名称（name）必须是非空文本"),
            Self::InvalidNameCharacters => {
                f.write_str("Skill 名称只能使用字母、数字、连字符或下划线")
            }
            Self::MissingDescription => f.write_str("SKILL.md 缺少用途说明（description）"),
            Self::InvalidDescription => {
                f.write_str("SKILL.md 的用途说明（description）必须是非空文本")
            }
            Self::InvalidInvocationPolicy(reason) => {
                write!(f, "无法读取调用策略 {INVOCATION_POLICY}：{reason}")
            }
            Self::DuplicateName => f.write_str("其他本地 Skill 声明了相同名称"),
            Self::ReservedName => f.write_str("该名称由应用保留给内置 Skill"),
        }
    }
}

#[derive(Debug)]
pub enum SkillLookupError<'a> {
    NotFound,
    Conflict,
    ReservedName,
    Invalid(&'a [SkillDiagnostic]),
}

#[derive(Debug)]
pub struct SkillCatalog {
    entries: Vec<SkillEntry>,
}

impl SkillCatalog {
    pub fn is_builtin(name: &str) -> bool {
        builtin_instructions(name).is_some()
    }

    pub(crate) fn scan(directory: &Path) -> io::Result<Self> {
        let children = match fs::read_dir(directory) {
            Ok(children) => children,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self { entries: vec![] });
            }
            Err(error) => return Err(error),
        };
        let mut entries = Vec::new();
        let mut names = HashMap::new();
        for child in children {
            let child = child?;
            if child.file_type()?.is_dir() {
                let entry = read_entry(child.path());
                if let Some(name) = &entry.name {
                    *names.entry(name.clone()).or_insert(0usize) += 1;
                }
                entries.push(entry);
            }
        }
        for entry in &mut entries {
            if let Some(name) = &entry.name {
                if Self::is_builtin(name) {
                    entry.diagnostics.push(SkillDiagnostic::ReservedName);
                }
                if names[name] > 1 {
                    entry.diagnostics.push(SkillDiagnostic::DuplicateName);
                }
            }
        }
        entries.sort_unstable_by(|left, right| left.directory.cmp(&right.directory));
        Ok(Self { entries })
    }

    pub fn entries(&self) -> &[SkillEntry] {
        &self.entries
    }

    pub fn available(&self) -> impl Iterator<Item = Skill<'_>> {
        self.entries.iter().filter_map(SkillEntry::skill)
    }

    pub fn available_for_matching(&self) -> impl Iterator<Item = Skill<'_>> {
        self.available()
            .filter(|skill| skill.invocation == Invocation::Automatic)
    }

    pub fn complete(&self, query: &str) -> Vec<String> {
        let query = query.to_lowercase();
        let mut names: Vec<_> = self
            .available()
            .filter(|skill| skill.name.to_lowercase().contains(&query))
            .map(|skill| skill.name.to_owned())
            .collect();
        for &(name, _) in BUILTINS {
            if name.contains(&query) {
                names.push(name.to_owned());
            }
        }
        names.sort_unstable();
        names
    }

    pub fn resolve(&self, name: &str) -> Result<Skill<'_>, SkillLookupError<'_>> {
        let Some(entry) = self
            .entries
            .iter()
            .find(|entry| entry.name.as_deref() == Some(name))
        else {
            return Err(SkillLookupError::NotFound);
        };
        if Self::is_builtin(name) {
            return Err(SkillLookupError::ReservedName);
        }
        if entry
            .diagnostics
            .iter()
            .any(|issue| matches!(issue, SkillDiagnostic::DuplicateName))
        {
            return Err(SkillLookupError::Conflict);
        }
        entry
            .skill()
            .ok_or(SkillLookupError::Invalid(&entry.diagnostics))
    }
}

fn read_entry(directory: PathBuf) -> SkillEntry {
    let metadata = read_metadata(&directory.join(INSTRUCTIONS_FILE));
    let mut entry = SkillEntry {
        directory,
        name: None,
        description: None,
        diagnostics: Vec::new(),
        invocation: Invocation::default(),
    };
    match metadata {
        Ok((metadata, body_error)) => {
            entry.name = text_field(
                &metadata["name"],
                SkillDiagnostic::MissingName,
                SkillDiagnostic::InvalidName,
                &mut entry.diagnostics,
            );
            if entry
                .name
                .as_ref()
                .is_some_and(|name| !name.chars().all(is_skill_name_character))
            {
                entry
                    .diagnostics
                    .push(SkillDiagnostic::InvalidNameCharacters);
            }
            entry.description = text_field(
                &metadata["description"],
                SkillDiagnostic::MissingDescription,
                SkillDiagnostic::InvalidDescription,
                &mut entry.diagnostics,
            );
            if let Some(error) = body_error {
                entry
                    .diagnostics
                    .push(SkillDiagnostic::UnreadableInstructions(error));
            }
        }
        Err(issue) => entry.diagnostics.push(issue),
    }
    match read_invocation(&entry.directory) {
        Ok(policy) => entry.invocation = policy,
        Err(issue) => entry
            .diagnostics
            .push(SkillDiagnostic::InvalidInvocationPolicy(issue)),
    }
    entry
}

fn read_invocation(directory: &Path) -> Result<Invocation, String> {
    let text = match fs::read_to_string(directory.join(INVOCATION_POLICY)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Invocation::default()),
        Err(error) => return Err(error.to_string()),
    };
    let documents = YamlLoader::load_from_str(&text).map_err(|error| error.to_string())?;
    let policy = match documents.as_slice() {
        [] => return Ok(Invocation::default()),
        [document @ Yaml::Hash(_)] => &document["policy"],
        _ => return Err("文件必须是一组 YAML 键值对".to_owned()),
    };
    match policy {
        Yaml::BadValue | Yaml::Null => Ok(Invocation::default()),
        Yaml::Hash(_) => match policy["allow_implicit_invocation"] {
            Yaml::Boolean(false) => Ok(Invocation::ExplicitOnly),
            Yaml::BadValue | Yaml::Boolean(true) => Ok(Invocation::default()),
            _ => Err("policy.allow_implicit_invocation 必须为 true 或 false".to_owned()),
        },
        _ => Err("policy 必须是一组 YAML 键值对".to_owned()),
    }
}

fn read_metadata(path: &Path) -> Result<(Yaml, Option<io::Error>), SkillDiagnostic> {
    let file = fs::File::open(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => SkillDiagnostic::MissingInstructions,
        _ => SkillDiagnostic::UnreadableInstructions(error),
    })?;
    let mut lines = BufReader::new(file).lines();
    let metadata = read_front_matter(&mut lines)?;
    Ok((metadata, lines.find_map(Result::err)))
}

fn read_front_matter(
    mut lines: impl Iterator<Item = io::Result<String>>,
) -> Result<Yaml, SkillDiagnostic> {
    let opening = lines
        .next()
        .transpose()
        .map_err(SkillDiagnostic::UnreadableInstructions)?;
    if !opening.is_some_and(|line| line.trim_start_matches('\u{feff}').trim_end() == "---") {
        return Err(SkillDiagnostic::MissingFrontMatter);
    }

    let mut header = String::new();
    for line in lines {
        let line = line.map_err(SkillDiagnostic::UnreadableInstructions)?;
        if line.trim_end() == "---" {
            let mut documents = YamlLoader::load_from_str(&header)
                .map_err(|error| SkillDiagnostic::InvalidYaml(error.to_string()))?;
            return match documents.pop() {
                Some(mapping @ Yaml::Hash(_)) if documents.is_empty() => Ok(mapping),
                _ => Err(SkillDiagnostic::InvalidMapping),
            };
        }
        header.push_str(&line);
        header.push('\n');
    }
    Err(SkillDiagnostic::UnclosedFrontMatter)
}

fn text_field(
    value: &Yaml,
    missing: SkillDiagnostic,
    invalid: SkillDiagnostic,
    diagnostics: &mut Vec<SkillDiagnostic>,
) -> Option<String> {
    if let Some(text) = value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        return Some(text.to_owned());
    }
    diagnostics.push(match value {
        Yaml::BadValue | Yaml::Null => missing,
        _ => invalid,
    });
    None
}
