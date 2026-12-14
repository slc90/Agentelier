#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArtifactColor {
    Primary,
    Secondary,
    Accent,
    Surface,
    Text,
    Muted,
    Grid,
    Lavender,
    Pink,
    Mint,
    Gold,
    Exact([u8; 3]),
}

impl ArtifactColor {
    pub(super) const ROLES: [(&str, Self); 11] = [
        ("primary", Self::Primary),
        ("secondary", Self::Secondary),
        ("accent", Self::Accent),
        ("surface", Self::Surface),
        ("text", Self::Text),
        ("muted", Self::Muted),
        ("grid", Self::Grid),
        ("lavender", Self::Lavender),
        ("pink", Self::Pink),
        ("mint", Self::Mint),
        ("gold", Self::Gold),
    ];

    pub(super) fn resolve(value: Option<&str>, default: Self) -> Result<Self, &'static str> {
        let Some(value) = value else {
            return Ok(default);
        };
        if let Some((_, color)) = Self::ROLES.iter().find(|(name, _)| *name == value) {
            return Ok(*color);
        }
        let reason = "颜色必须使用主题色名或 #RRGGBB";
        let hex = value
            .strip_prefix('#')
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .ok_or(reason)?;
        let channel = |start| u8::from_str_radix(&hex[start..start + 2], 16).map_err(|_| reason);
        Ok(Self::Exact([channel(0)?, channel(2)?, channel(4)?]))
    }
}
