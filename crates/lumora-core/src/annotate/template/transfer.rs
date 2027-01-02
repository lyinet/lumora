//! Freeze the exact styles shown in the import dialog. Neither a second read of
//! the shared file nor the current menu filter can change a confirmed choice.
use super::*;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid annotation template export")
}

pub(super) fn read_entries(path: &Path) -> io::Result<Vec<Option<NamedTemplate>>> {
    let bytes = read_template_bytes(path, MAX_IMPORT_BYTES)?;
    let entries = match serde_json::from_slice(&bytes).map_err(|_| invalid())? {
        ImportedTemplates::Versioned { version: EXPORT_VERSION, entries }
        | ImportedTemplates::Legacy { entries, .. } => entries,
        ImportedTemplates::Versioned { .. } => return Err(invalid()),
    };
    Ok(entries
        .into_iter()
        .map(|row| {
            let StoredEntry::Named { name, template, .. } = row else { return None };
            let name = name.trim();
            let template = AnnotationTemplate::from_config(template)?;
            (TemplateLibrary::valid_name(name) && template.is_valid())
                .then(|| NamedTemplate { name: name.into(), template })
        })
        .collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportChoice {
    Skip,
    Rename,
}

#[derive(Debug)]
pub enum ImportCommit {
    Stale(TemplateLibrary),
    Applied { library: TemplateLibrary, imported: usize, skipped: usize },
}

pub struct ImportPreview {
    previous: TemplateLibrary,
    entries: Vec<NamedTemplate>,
    skip: Option<TemplateLibrary>,
    rename: Option<TemplateLibrary>,
}

impl TemplateLibrary {
    /// The interactive path requires a complete, valid portable library. Never
    /// offer a choice which would silently drop a malformed or excess row.
    pub fn preview_import(&self, source: &Path) -> io::Result<ImportPreview> {
        let entries = read_entries(source)?.into_iter().collect::<Option<Vec<_>>>().ok_or_else(invalid)?;
        if entries.len() > MAX_TEMPLATES {
            return Err(invalid());
        }
        let build = |choice| {
            let mut library = self.clone();
            for entry in &entries {
                let added = match library.conflicting_index(&entry.name, None) {
                    Some(_) if choice == ImportChoice::Skip => continue,
                    Some(i) => library.add_numbered_copy(i, &entry.name, entry.template),
                    None => library.add(&entry.name, entry.template),
                };
                if !added {
                    return None;
                }
            }
            Some(library)
        };
        let skip = build(ImportChoice::Skip);
        let rename = build(ImportChoice::Rename);
        Ok(ImportPreview { previous: self.clone(), entries, skip, rename })
    }
}

impl ImportPreview {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn available(&self, choice: ImportChoice) -> bool {
        !self.is_empty()
            && match choice {
                ImportChoice::Skip => self.skip.is_some(),
                ImportChoice::Rename => self.rename.is_some(),
            }
    }

    /// Incoming spelling, whether Skip omits it and the exact name under Rename.
    /// A generated suffix can itself collide with a later incoming name.
    pub fn rows(&self) -> impl Iterator<Item = (&str, bool, Option<&str>)> {
        self.entries.iter().enumerate().map(|(i, entry)| {
            let conflict = self.previous.conflicting_name(&entry.name, None).is_some()
                || self.entries[..i].iter().any(|prior| prior.name.to_lowercase() == entry.name.to_lowercase());
            let renamed =
                self.rename.as_ref().map(|library| library.entries[self.previous.entries.len() + i].name.as_str());
            (entry.name.as_str(), conflict, renamed)
        })
    }

    pub fn commit(self, choice: ImportChoice, path: &Path, fallback: &str) -> io::Result<ImportCommit> {
        if !self.available(choice) {
            return Err(invalid());
        }
        let library = match choice {
            ImportChoice::Skip => self.skip,
            ImportChoice::Rename => self.rename,
        }
        .ok_or_else(invalid)?;
        let current = self.previous.reload_for_edit(path, fallback)?;
        if current != self.previous {
            return Ok(ImportCommit::Stale(current));
        }
        let imported = library.entries.len() - current.entries.len();
        if imported != 0 {
            library.store(path)?;
        }
        Ok(ImportCommit::Applied { library, imported, skipped: self.entries.len() - imported })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> (std::path::PathBuf, std::path::PathBuf, TemplateLibrary) {
        let dir = std::env::temp_dir().join(format!("transfer-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let local = dir.join(TEMPLATE_FILE);
        let mut library = TemplateLibrary::default();
        assert!(library.add("Work", AnnotationTemplate::red_arrow()));
        assert!(library.set_default_index(Some(0)));
        library.store(&local).unwrap();
        (local, dir.join("portable.json"), library)
    }

    #[test]
    fn legacy_single_slot_and_unversioned_import_preserve_local_data_on_failure_and_retry() {
        for choice in [ImportChoice::Skip, ImportChoice::Rename] {
            let (local, source, _) = fixture("legacy");
            let arrow = AnnotationTemplate::red_arrow();
            let blue = AnnotationTemplate::blue_box();
            let old = serde_json::to_vec(&arrow).unwrap();
            fs::write(&local, &old).unwrap();
            let incoming = serde_json::json!({"entries": [
                {"name": " mine ", "template": blue, "pinned": true, "use_count": 42},
                {"name": "Other", "template": blue}
            ]});
            fs::write(&source, incoming.to_string()).unwrap();
            let previous = TemplateLibrary::load(&local, "Mine").unwrap();
            let plan = previous.preview_import(&source).unwrap();
            assert_eq!(plan.rows().next(), Some(("mine", true, Some("mine (2)"))));
            assert_eq!(fs::read(&local).unwrap(), old);
            let busy = local.with_extension(format!("json.{}.tmp", std::process::id()));
            fs::write(&busy, b"other writer").unwrap();
            assert!(plan.commit(choice, &local, "我的模板").is_err());
            assert_eq!(fs::read(&local).unwrap(), old);
            assert_eq!(fs::read(&busy).unwrap(), b"other writer");
            fs::remove_file(busy).unwrap();
            let retry = previous.preview_import(&source).unwrap();
            let ImportCommit::Applied { library, imported, skipped } =
                retry.commit(choice, &local, "我的模板").unwrap()
            else {
                panic!("legacy label changed during preview")
            };
            let skip = choice == ImportChoice::Skip;
            assert_eq!((imported, skipped), if skip { (1, 1) } else { (2, 0) });
            assert_eq!(library.entries()[0].template, arrow);
            assert_eq!(library.entries()[1].name, if skip { "Other" } else { "mine (2)" });
            assert_eq!(library.entries()[1].template, blue);
            assert!(!library.is_pinned(1));
            assert_eq!(library.use_count(1), 0);
            assert_eq!(TemplateLibrary::load(&local, "我的模板").unwrap(), library);
            fs::remove_dir_all(local.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn preview_is_frozen_and_distinguishes_skip_from_numbering_in_file_order() {
        for choice in [ImportChoice::Skip, ImportChoice::Rename] {
            let (local, source, original) = fixture("names");
            let style = AnnotationTemplate::blue_box();
            let entries =
                [" work ", "work (2)", "Work"].map(|name| NamedTemplate { name: name.into(), template: style });
            fs::write(&source, serde_json::to_vec(&TemplateExport { version: 1, entries: &entries }).unwrap()).unwrap();
            let plan = original.preview_import(&source).unwrap();
            assert_eq!(
                plan.rows().collect::<Vec<_>>(),
                [
                    ("work", true, Some("work (2)")),
                    ("work (2)", false, Some("work (3)")),
                    ("Work", true, Some("Work (4)"))
                ]
            );
            fs::write(&source, b"changed while reviewing").unwrap();
            let ImportCommit::Applied { library, imported, skipped } = plan.commit(choice, &local, "Mine").unwrap()
            else {
                panic!()
            };
            assert_eq!((imported, skipped), if choice == ImportChoice::Skip { (1, 2) } else { (3, 0) });
            assert_eq!(TemplateLibrary::load(&local, "Mine").unwrap(), library);
            assert_eq!(library.default_index(), Some(0));
            assert_eq!(library.entries[0], original.entries[0]);
            assert!(library.entries[1..].iter().all(|e| e.template == style));
            fs::remove_dir_all(local.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn empty_malformed_and_over_capacity_never_publish_partial_results() {
        let (local, source, mut original) = fixture("capacity");
        let style = AnnotationTemplate::blue_box();
        for i in 1..MAX_TEMPLATES - 1 {
            assert!(original.add(&i.to_string(), style));
        }
        original.store(&local).unwrap();
        let before = fs::read(&local).unwrap();
        let mut incoming = TemplateLibrary::default();
        incoming.export_json(&source).unwrap();
        let empty = original.preview_import(&source).unwrap();
        assert!(empty.is_empty());
        assert!(empty.commit(ImportChoice::Skip, &local, "Mine").is_err());
        incoming.add("Work", style);
        incoming.add("New", style);
        incoming.export_json(&source).unwrap();
        let preview = original.preview_import(&source).unwrap();
        assert!(preview.available(ImportChoice::Skip));
        assert!(!preview.available(ImportChoice::Rename));
        assert!(preview.commit(ImportChoice::Rename, &local, "Mine").is_err());
        incoming.add("Other", style);
        incoming.export_json(&source).unwrap();
        assert!(!original.preview_import(&source).unwrap().available(ImportChoice::Skip));
        let malformed = serde_json::json!({"version":1,"entries":[incoming.entries[1], {"name":"broken"}]});
        fs::write(&source, malformed.to_string()).unwrap();
        assert!(original.preview_import(&source).is_err());
        assert_eq!(fs::read(&local).unwrap(), before);
        fs::remove_dir_all(local.parent().unwrap()).unwrap();
    }

    #[test]
    fn stale_library_or_blocked_atomic_save_keeps_disk_and_other_files_intact() {
        let (local, source, original) = fixture("blocked");
        original.export_json(&source).unwrap();
        let before = fs::read(&local).unwrap();
        let temp = local.with_extension(format!("json.{}.tmp", std::process::id()));
        fs::write(&temp, b"busy").unwrap();
        let plan = || original.preview_import(&source).unwrap();
        assert!(plan().commit(ImportChoice::Rename, &local, "Mine").is_err());
        assert_eq!(fs::read(&local).unwrap(), before);
        assert_eq!(fs::read(&temp).unwrap(), b"busy");
        assert!(matches!(
            plan().commit(ImportChoice::Skip, &local, "Mine"),
            Ok(ImportCommit::Applied { imported: 0, skipped: 1, .. })
        ));
        fs::remove_file(temp).unwrap();
        let stale = plan();
        let mut external = original.clone();
        external.rename(0, "Revised");
        external.store(&local).unwrap();
        assert!(
            matches!(stale.commit(ImportChoice::Rename, &local, "Mine"), Ok(ImportCommit::Stale(current)) if current == external)
        );
        assert_eq!(TemplateLibrary::load(&local, "Mine").unwrap(), external);
        assert_eq!(fs::read_dir(local.parent().unwrap()).unwrap().count(), 2);
        fs::remove_dir_all(local.parent().unwrap()).unwrap();
    }
}
