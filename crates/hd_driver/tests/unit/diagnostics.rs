use hd_base::diag::{Code, Severity};
use hd_driver::diagnostics::{Diag, Edit, Files, Fix, Label, decode, encode, from_output};
use hd_driver::testing::report_stop;

mod tests {
    use super::{Code, Edit, Fix, Severity};

    #[test]
    fn encoded_diagnostics_decode_equal() {
        let mut warned = Diag::new(Some(Code::named("unknown-name")), Severity::Warning, "w");
        warned.file = Some("src/a.hd".to_owned());
        (
            warned.line,
            warned.column,
            warned.end_line,
            warned.end_column,
        ) = (Some(1), Some(2), Some(3), Some(4));
        warned.fixes.push(Fix {
            message: "fix".to_owned(),
            exact: true,
            edits: vec![Edit {
                file: "src/a.hd".to_owned(),
                start: 1,
                end: 2,
                text: "é".to_owned(),
            }],
        });
        warned.labels.push(super::Label {
            message: "previous implementation".into(),
            file: Some("src/b.hd".into()),
            line: Some(2),
            column: Some(3),
            end_line: Some(2),
            end_column: Some(8),
        });
        let diags = vec![warned, Diag::error(None, "no code")];
        assert_eq!(super::decode(&super::encode(&diags)), Some(diags));
        assert_eq!(super::decode(&[1, 0, 0]), None);
    }

    use hd_base::diag::DiagBuf;
    use hd_base::{NotImplemented, Stage};

    use super::{Diag, Files, report_stop};

    /// A body that a stage's verifier refuses stops the build; the stop
    /// reads as a compiler bug with no code, never as `unsupported`.
    #[test]
    fn a_verifier_failure_reports_an_internal_error() {
        let why = "it breaks invariant 14 at %1: reserved slot never filled";
        let mut diags = DiagBuf::default();
        let bug = NotImplemented::bug(Stage::Body, why.to_owned());
        report_stop(&mut diags, Stage::Body, &bug);
        // A construct this build lacks still reads as `unsupported`.
        let lacks = NotImplemented::new(Stage::Emit, "x");
        report_stop(&mut diags, Stage::Emit, &lacks);
        // Installs the stages.
        let _ = hd_testkit::warm_std_store();
        let files = Files {
            names: &[],
            modules: &[],
            roots: &[],
            text: &|_| panic!("no diagnostic has a place"),
        };
        let reports = files.settle(&mut diags);
        let bug = "internal-error: the compiler hit a bug in stage Body";
        assert_eq!(
            reports,
            [
                Diag::error(None, &format!("{bug} ({why}); please report it")),
                Diag::error(Some(Code::UNSUPPORTED), "stage Emit: x is not supported"),
            ]
        );
    }

    #[test]
    fn a_std_instance_invariant_keeps_its_file_in_single_file_diagnostics() {
        use hd_base::{FileId, Span};
        use hd_project::MemorySources;
        let mut sources = MemorySources::default();
        sources.insert("param.hd", include_str!("programs/diagnostics/param.hd"));
        let store = hd_testkit::warm_std_store();
        let host = hd_testkit::serial_host(&sources, &store);
        let mut out = hd_driver::build(&host, "app", &hd_driver::Goal::Analyze);
        assert!(!out.diags.has_errors(), "{}", out.render());
        let file = out.files.iter().position(|f| f == "<std>/ops.hd").unwrap();
        let text = &out.texts[file];
        let body = text.find("    fn default() -> bool:\n").unwrap();
        let lo = body + text[body..].find("false").unwrap();
        let text = text.clone();
        let span = Span {
            file: FileId::from_raw(u32::try_from(file).unwrap()),
            lo: u32::try_from(lo).unwrap(),
            hi: u32::try_from(lo + 5).unwrap(),
        };
        let why = "it breaks invariant 24 at %2: injected std instance finding";
        let stop = NotImplemented::bug(Stage::Collect, why.to_owned()).at(span);
        let mut found = DiagBuf::default();
        report_stop(&mut found, Stage::Collect, &stop);
        let user = Span {
            file: FileId::from_raw(
                u32::try_from(out.files.iter().position(|f| f == "param.hd").unwrap()).unwrap(),
            ),
            lo: 0,
            hi: 3,
        };
        found.error(Code::named("type-mismatch"), user, "injected input finding");
        found.add_fix("edit", hd_base::diag::FixSafety::Exact, &[(user, "true")]);
        out.add(&found);
        let reported = super::from_output(&out, Some("scratch/param.hd"));
        let std = reported
            .iter()
            .find(|d| d.message.contains("invariant 24"))
            .unwrap();
        assert_eq!(std.file.as_deref(), Some("<std>/ops.hd"));
        let line = text[..lo].matches('\n').count() + 1;
        assert!(line > 2);
        assert_eq!((std.line, std.column), (Some(line), Some(9)));
        let input = reported
            .iter()
            .find(|d| d.message == "injected input finding")
            .unwrap();
        assert_eq!(input.file.as_deref(), Some("scratch/param.hd"));
        assert_eq!(input.fixes[0].edits[0].file, "scratch/param.hd");
    }
}
