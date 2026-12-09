use crate::FileReference;
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub(crate) struct ReferenceText<'a> {
    pub(crate) text: &'a str,
    files: &'a [FileReference],
}

impl<'a> ReferenceText<'a> {
    pub(crate) fn new(text: &'a str, files: &'a [FileReference]) -> Self {
        Self { text, files }
    }

    pub(crate) fn suffix_after(self, offset: usize) -> Option<&'a str> {
        let index = self.files.partition_point(|file| file.range.end <= offset);
        if let Some(file) = self.files.get(index) {
            if file.range.contains(&offset) {
                return None;
            }
            return Some(&self.text[offset + 1..file.range.start]);
        }
        Some(&self.text[offset + 1..])
    }

    pub(crate) fn math_source(self) -> Cow<'a, str> {
        let mut text = Cow::Borrowed(self.text);
        for file in self.files {
            let path = &self.text[file.range.clone()];
            if path.contains('$') {
                // Keep Markdown's byte offsets aligned with the submitted text.
                text.to_mut()
                    .replace_range(file.range.clone(), &path.replace('$', "x"));
            }
        }
        text
    }
}
