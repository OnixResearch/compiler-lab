use super::checker::{CheckerStage, CheckerVerdict, TimeRecord};
use super::*;
use crate::process::{ProcessOutput, ProcessStatus, ProcessTermination, UnknownTermination};

/// A small base theory with the exact interpretation anchors of the pinned library.
fn base() -> String {
    let mut text = String::from(
        "delimiter $ ( ) , $;\n\
         strict provable sort wff;\n\
         sort nat;\n\
         strict free sort hex;\n\
         term im (p q: wff): wff; infixr im: $->$ prec 25;\n\
         term not (p: wff): wff; prefix not: $~$ prec 41;\n\
         axiom ax_1 (a b: wff): $ a -> b -> a $;\n\
         axiom ax_mp (a b: wff): $ a -> b $ > $ a $ > $ b $;\n\
         term d0: nat; prefix d0: $0$ prec max;\n\
         term suc (n: nat): nat;\n",
    );
    for value in 1..=16 {
        text.push_str(&format!(
            "def d{value}: nat = $ suc {} $; prefix d{value}: ${value}$ prec max;\n",
            value - 1
        ));
    }
    text.push_str(
        "term eq (a b: nat): wff; infixl eq: $=$ prec 50;\n\
         term add (a b: nat): nat; infixl add: $+$ prec 64;\n\
         term mul (a b: nat): nat; infixl mul: $*$ prec 70;\n\
         def ne (a b: nat): wff = $ ~ a = b $; infixl ne: $!=$ prec 50;\n\
         def lt (a b: nat): wff; infixl lt: $<$ prec 50;\n\
         def div (a b: nat): nat; infixl div: $//$ prec 70;\n\
         def mod (a b: nat): nat; infixl mod: $%$ prec 70;\n\
         theorem divmod (a b: nat): $ b * (a // b) + a % b = a $;\n\
         theorem modlt (a b: nat): $ b != 0 -> a % b < b $;\n\
         def pr (a b: nat): nat; infixr pr: $,$ prec 55;\n\
         def cons (a b: nat): nat = $ suc (a, b) $; infixr cons: $:$ prec 91;\n",
    );
    for digit in 0..16u32 {
        text.push_str(&format!(
            "term x{}: hex;\n",
            char::from_digit(digit, 16).unwrap()
        ));
    }
    text.push_str("term h2n: hex > nat; coercion h2n: hex > nat;\n");
    for digit in 0..16u32 {
        text.push_str(&format!(
            "axiom h2n{0}: $ x{0} = {1} $;\n",
            char::from_digit(digit, 16).unwrap(),
            digit
        ));
    }
    text.push_str("def hex (a: nat) (x: hex): nat = $ a * 16 + x $;\ninfixl hex: $:x$ prec 120;\n");
    text
}

fn hex_chain(digits: &str) -> String {
    digits
        .chars()
        .map(|digit| format!("x{digit}"))
        .collect::<Vec<_>>()
        .join(" :x ")
}

const ENDPOINT: &str =
    "theorem endpoint_small (a: nat): $ 3 : 5 : umul a (uadd 3 5) : 0 = 3 : 5 : umul a 8 : 0 $;";
const FOLD: &str = "theorem ufold_small: $ uadd 3 5 = 8 $;";
const LEMMA: &str = "theorem fold_small: $ 3 + 5 = 8 $;";

fn definitions() -> Vec<String> {
    vec![
        format!("def modulus: nat = $ {} $;", hex_chain("10000000000000000")),
        "def uadd (a b: nat): nat = $ (a + b) % modulus $;".into(),
        "def umul (a b: nat): nat = $ (a * b) % modulus $;".into(),
        format!("def wmax: nat = $ {} $;", hex_chain("7fffffffffffffff")),
    ]
}

fn theory() -> String {
    let mut text = String::from("import \"base.mm0\";\n");
    for definition in definitions() {
        text.push_str(&definition);
        text.push('\n');
    }
    for theorem in [LEMMA, FOLD, ENDPOINT] {
        text.push_str(theorem);
        text.push('\n');
    }
    text
}

fn bases() -> BTreeMap<String, String> {
    BTreeMap::from([("base.mm0".to_owned(), base())])
}

fn flattened() -> String {
    String::from_utf8(spec::join(&theory(), &bases()).unwrap().bytes).unwrap()
}

const BEFORE: &str = "ngraph-ir/0 ngraph-i64/0\n\
subject authored 9551e321f433f40d000000000000000000000000000000000000000000000000 closure -\n\
slot input i64\n\
%0 = input 0\n\
%1 = const i64 3\n\
%2 = const i64 5\n\
%3 = i64.add %1 %2\n\
%4 = i64.mul %0 %3\n\
out %1\n\
out %2\n\
out %4\n";

fn after() -> String {
    BEFORE.replace("%3 = i64.add %1 %2", "%3 = const i64 8")
}

const CERTIFICATE: &str = "ngraph-cert/0 ngraph-sem/0 1 0 3 1 2 3 5 8";

fn subject_bytes() -> SubjectBytes {
    SubjectBytes {
        before: BEFORE.as_bytes().to_vec(),
        after: after().into_bytes(),
        certificate: CERTIFICATE.as_bytes().to_vec(),
    }
}

fn axioms() -> Vec<String> {
    spec::statements(&base())
        .unwrap()
        .into_iter()
        .filter(|statement| statement.kind == Kind::Axiom)
        .map(|statement| statement.canonical())
        .collect()
}

fn material() -> Material {
    let theory = theory();
    let specification = flattened();
    let digest = |text: &str| sha256_bytes(text.as_bytes());
    Material {
        frozen: Frozen {
            checker: CheckerRequest {
                profile: "mm0-c-parser-v1".into(),
                build: "cc -O2 main.c -o mm0-c".into(),
                flags: vec!["-O2".into()],
                defines: Vec::new(),
                parser_enabled: true,
            },
            obligation_profile: OBLIGATION_PROFILE.into(),
            specification: FrozenSpecification {
                theory_sha256: digest(&theory),
                imports: vec!["base.mm0".into()],
                flattened_sha256: digest(&specification),
            },
            approved_axioms: axioms(),
            definitions: definitions(),
            interpretation: Interpretation {
                modulus: "modulus".into(),
                add: "uadd".into(),
                mul: "umul".into(),
            },
            obligations: vec![
                Obligation {
                    role: Role::EndpointEquivalence,
                    declaration: ENDPOINT.into(),
                    subject: Some("small".into()),
                    step: None,
                },
                Obligation {
                    role: Role::FoldFact,
                    declaration: FOLD.into(),
                    subject: Some("small".into()),
                    step: Some(0),
                },
                Obligation {
                    role: Role::Lemma,
                    declaration: LEMMA.into(),
                    subject: None,
                    step: None,
                },
            ],
            subjects: vec![FrozenSubject {
                name: "small".into(),
                representation: subject::REPRESENTATION.into(),
                certificate_format: subject::CERTIFICATE.into(),
                before_sha256: digest(BEFORE),
                after_sha256: digest(&after()),
                certificate_sha256: digest(CERTIFICATE),
            }],
        },
        theory: theory.into_bytes(),
        specification: specification.into_bytes(),
        subjects: BTreeMap::from([("small".to_owned(), subject_bytes())]),
        specification_path: PathBuf::from("specification.mm0"),
        proof_path: PathBuf::from("proof.mmb"),
    }
}

fn parsed(material: &Material) -> Parsed {
    Parsed {
        statements: spec::statements(std::str::from_utf8(&material.specification).unwrap())
            .unwrap(),
    }
}

fn base_map() -> BTreeMap<String, Kind> {
    base_declarations(&bases()).unwrap()
}

#[test]
fn the_pins_qualify_one_parser_enabled_build() {
    let pins = checker::pins().expect("The pins parse");
    assert_eq!(pins.profile, "mm0-c-parser-v1");
    assert!(pins.checker.parser_enabled && pins.checker.defines.is_empty());
    assert!(!pins.negative_checker.parser_enabled);
    assert_eq!(pins.negative_checker.defines, ["NO_PARSER"]);
    for prohibited in ["NO_PARSER", "BARE", "HIGHWATER"] {
        assert!(
            pins.checker
                .prohibited_defines
                .contains(&prohibited.to_owned())
        );
    }
    for digests in [
        &pins.checker.binary_sha256,
        &pins.negative_checker.binary_sha256,
        &pins.measurement.binary_sha256,
    ] {
        assert!(digests.values().all(|digest| is_digest(digest)));
    }
    assert_ne!(
        pins.checker.binary_sha256.get("x86_64-linux"),
        pins.negative_checker.binary_sha256.get("x86_64-linux")
    );
    assert_eq!(
        pins.mm0.base_theory.keys().collect::<Vec<_>>(),
        ["peano.mm0", "peano_hex.mm0"]
    );
    assert!(!pins.producer.trusted_for_admission);
}

#[test]
fn the_control_fixtures_match_their_manifest() {
    for name in [
        "sorry.mm0",
        "sorry.mmb",
        "oracle.mm0",
        "oracle.mmb",
        "oracle-named-sorry.mm0",
        "different.mm0",
        "different.mmb",
    ] {
        assert!(
            controls::fixture(name).is_some(),
            "The fixture {name} differs from its manifest"
        );
    }
    assert!(controls::fixture("absent.mmb").is_none());
    assert_eq!(controls::REQUIRED.len(), 23);
    let manifest: Value = serde_json::from_str(controls::MANIFEST).unwrap();
    for (fixture, name, bytes) in [
        (
            "sorry",
            "sorry.mm1",
            &include_bytes!("controls/sorry.mm1")[..],
        ),
        (
            "oracle",
            "oracle.mm1",
            &include_bytes!("controls/oracle.mm1")[..],
        ),
        (
            "different",
            "different.mm1",
            &include_bytes!("controls/different.mm1")[..],
        ),
    ] {
        assert_eq!(
            manifest["fixtures"][fixture]["files"][name],
            sha256_bytes(bytes).as_str(),
            "The source {name} differs from its manifest"
        );
    }
}

#[test]
fn the_lexer_refuses_bytes_outside_the_grammar() {
    for text in [
        "sort a;\t",
        "sort a;\r\n",
        "sort é;",
        "sort a; -- no newline",
        "axiom a: $ open",
        "sort 0a;",
        "sort a; @",
    ] {
        assert!(spec::statements(text).is_err(), "{text:?} lexed");
    }
    assert!(spec::statements("sort a;\n-- comment\n").is_ok());
}

#[test]
fn declarations_compare_by_tokens_and_collapsed_math() {
    let left = spec::declaration("axiom ax_1 (a b: wff): $ a -> b -> a $;").unwrap();
    let right = spec::declaration("axiom ax_1 ( a  b :wff ) :\n$a ->  b -> a$ ;").unwrap();
    assert_eq!(left.canonical(), right.canonical());
    let renamed = spec::declaration("axiom ax_2 (a b: wff): $ a -> b -> a $;").unwrap();
    assert_ne!(left.canonical(), renamed.canonical());
    let changed = spec::declaration("axiom ax_1 (a b: wff): $ a -> b -> b $;").unwrap();
    assert_ne!(left.canonical(), changed.canonical());
    assert!(spec::declaration("sort a; sort b;").is_err());
    let modus = spec::declaration("axiom ax_mp (a b: wff): $ a -> b $ > $ a $ > $ b $;").unwrap();
    assert_eq!(modus.hypotheses(), 2);
    assert_eq!(modus.conclusion(), Some("b"));
}

#[test]
fn only_a_hypothesis_free_variable_conclusion_is_an_arbitrary_proposition() {
    for (text, arbitrary) in [
        ("axiom oracle_any (p: wff): $ p $;", true),
        ("axiom sorry (p: wff): $ p $;", true),
        ("axiom ax_mp (a b: wff): $ a -> b $ > $ a $ > $ b $;", false),
        ("axiom ax_1 (a b: wff): $ a -> b -> a $;", false),
        ("axiom itru: $ T. $;", false),
    ] {
        let statement = spec::declaration(text).unwrap();
        assert_eq!(spec::arbitrary_proposition(&statement), arbitrary, "{text}");
    }
}

#[test]
fn the_join_matches_the_mm0_rs_text_inclusion() {
    let bases = BTreeMap::from([
        ("a.mm0".to_owned(), "sort a;\n".to_owned()),
        (
            "b.mm0".to_owned(),
            "import \"a.mm0\";\nsort b;\n".to_owned(),
        ),
    ]);
    let joined = spec::join("import \"b.mm0\";\nimport \"a.mm0\";\nsort c;\n", &bases).unwrap();
    // Each import statement is replaced. Its newline stays. A repeated import vanishes.
    assert_eq!(
        String::from_utf8(joined.bytes).unwrap(),
        "sort a;\n\nsort b;\n\n\nsort c;\n"
    );
    assert_eq!(joined.imports, ["b.mm0", "a.mm0"]);
    assert!(spec::join("import \"c.mm0\";\n", &bases).is_err());
    // Like mm0-rs, a file that already entered is not included again, so a self import vanishes.
    let cycle = BTreeMap::from([(
        "a.mm0".to_owned(),
        "import \"a.mm0\";\nsort a;\n".to_owned(),
    )]);
    let joined = spec::join("import \"a.mm0\";\n", &cycle).unwrap();
    assert_eq!(String::from_utf8(joined.bytes).unwrap(), "\nsort a;\n\n");
}

#[test]
fn the_math_parser_follows_mm0_precedence() {
    let material = material();
    let parsed = parsed(&material);
    let environment = spec::Environment::new(&parsed.statements).unwrap();
    let variables = BTreeSet::from(["a".to_owned()]);
    let upto = parsed.statements.len();
    let term = environment
        .parse("3 : 5 : umul a (uadd 3 5) : 0", &variables, upto)
        .unwrap();
    let MathTerm::Apply(cons, arguments) = &term else {
        panic!("The list is an application");
    };
    assert_eq!(cons, "cons");
    assert_eq!(arguments[0], MathTerm::Apply("d3".into(), Vec::new()));
    let equation = environment
        .parse("a + 3 * 5 = 0", &variables, upto)
        .unwrap();
    assert_eq!(
        equation,
        MathTerm::Apply(
            "eq".into(),
            vec![
                MathTerm::Apply(
                    "add".into(),
                    vec![
                        MathTerm::Variable("a".into()),
                        MathTerm::Apply(
                            "mul".into(),
                            vec![
                                MathTerm::Apply("d3".into(), Vec::new()),
                                MathTerm::Apply("d5".into(), Vec::new())
                            ]
                        )
                    ]
                ),
                MathTerm::Apply("d0".into(), Vec::new())
            ]
        )
    );
    assert!(
        environment
            .parse("umul a uadd 3 5", &variables, upto)
            .is_err(),
        "An application argument needs parentheses"
    );
    assert!(environment.parse("3 :", &variables, upto).is_err());
    assert!(environment.parse("b", &variables, upto).is_err());
}

#[test]
fn closed_numerals_evaluate_in_the_standard_model() {
    let material = material();
    let parsed = parsed(&material);
    let environment = spec::Environment::new(&parsed.statements).unwrap();
    let upto = parsed.statements.len();
    let value = |text: &str| {
        let term = environment.parse(text, &BTreeSet::new(), upto).unwrap();
        spec::numeral(&environment, &term, upto)
    };
    assert_eq!(value("16"), Some(16));
    assert_eq!(value("x7 :x xf"), Some(0x7f));
    assert_eq!(value("modulus"), Some(1 << 64));
    assert_eq!(value("wmax"), Some((1 << 63) - 1));
    assert_eq!(value("3 + 5 * 2"), Some(13));
    assert_eq!(value("uadd 3 5"), None, "An abstract mod is not a numeral");
}

#[test]
fn the_synthetic_submission_passes_every_specification_stage() {
    let material = material();
    let parsed = parsed(&material);
    let base = base_map();
    for check in [
        assumption_check(&parsed, &material.frozen, Some(&base)),
        definitions_check(&parsed, &material.frozen, Some(&base)),
        interpretation_check(&parsed, &material.frozen),
        obligations_check(&parsed, &material.frozen, Some(&base)),
        claim_check(Some(&parsed), &material).0,
        theory_check(&material, Some(&bases())),
        identity_checks(&material).0,
        identity_checks(&material).1,
    ] {
        assert_eq!(check.verdict, Verdict::Passed, "{check:?}");
    }
    let (_, claims) = claim_check(Some(&parsed), &material);
    assert_eq!(claims.len(), 2);
    assert!(claims.iter().all(|claim| claim["matched"] == true));
}

fn with_specification(material: &Material, text: String) -> Material {
    let mut changed = material.clone();
    changed.specification = text.into_bytes();
    changed
}

#[test]
fn the_assumption_policy_binds_full_axiom_declarations() {
    let material = material();
    let base = base_map();
    let check = |text: String| {
        let changed = with_specification(&material, text);
        assumption_check(&parsed(&changed), &changed.frozen, Some(&base))
    };
    let flattened = flattened();
    for (changed, expected) in [
        (
            format!("{flattened}axiom sorry (p: wff): $ p $;\n"),
            "The axiom sorry concludes an arbitrary proposition",
        ),
        (
            format!("{flattened}theorem t: $ 0 = 0 $; axiom hidden (p: wff): $ p -> p $;\n"),
            "The axiom hidden is not an approved declaration",
        ),
        (
            flattened.replace(
                "axiom ax_1 (a b: wff): $ a -> b -> a $;",
                "axiom ax_1 (a b: wff): $ a -> b -> b $;",
            ),
            "The axiom ax_1 is not an approved declaration",
        ),
        (
            flattened.replace("axiom ax_1 (a b: wff): $ a -> b -> a $;", ""),
            "The approved axiom is absent",
        ),
    ] {
        let check = check(changed);
        assert_eq!(check.verdict, Verdict::Refused);
        assert!(
            check
                .findings
                .iter()
                .any(|finding| finding.contains(expected)),
            "{expected}: {:?}",
            check.findings
        );
    }
    let mut foreign = material.frozen.clone();
    foreign
        .approved_axioms
        .push("axiom oracle (p: wff): $ p -> p $;".into());
    let changed = with_specification(
        &material,
        format!("{flattened}axiom oracle (p: wff): $ p -> p $;\n"),
    );
    let check = assumption_check(&parsed(&changed), &foreign, Some(&base));
    assert!(
        check
            .findings
            .iter()
            .any(|finding| finding.contains("not a pinned base-theory declaration")),
        "{:?}",
        check.findings
    );
}

#[test]
fn changed_definitions_and_interpretation_operations_refuse() {
    let material = material();
    let base = base_map();
    let changed = with_specification(
        &material,
        flattened().replace("(a + b) % modulus", "(a * b) % modulus"),
    );
    let parsed = parsed(&changed);
    assert_eq!(
        definitions_check(&parsed, &changed.frozen, Some(&base)).verdict,
        Verdict::Refused
    );
    let interpretation = interpretation_check(&parsed, &changed.frozen);
    assert!(
        interpretation
            .findings
            .iter()
            .any(|finding| finding.contains("is not 64-bit wrapping +")),
        "{:?}",
        interpretation.findings
    );
    let wrong_modulus = with_specification(
        &material,
        flattened().replace(&hex_chain("10000000000000000"), &hex_chain("100000000")),
    );
    let check = interpretation_check(&parsed_of(&wrong_modulus), &wrong_modulus.frozen);
    assert!(
        check
            .findings
            .iter()
            .any(|finding| finding.contains("does not denote 2^64"))
    );
    let abstract_definition = with_specification(
        &material,
        flattened().replace("def wmax: nat = $", "def wmax: nat; def wmax2: nat = $"),
    );
    let check = definitions_check(
        &parsed_of(&abstract_definition),
        &abstract_definition.frozen,
        Some(&base),
    );
    assert!(
        check
            .findings
            .iter()
            .any(|finding| finding.contains("is abstract"))
    );
}

fn parsed_of(material: &Material) -> Parsed {
    parsed(material)
}

#[test]
fn obligations_need_every_frozen_theorem_and_no_extra_one() {
    let material = material();
    let base = base_map();
    let missing = with_specification(&material, flattened().replace(ENDPOINT, ""));
    let check = obligations_check(&parsed(&missing), &missing.frozen, Some(&base));
    assert!(
        check
            .findings
            .iter()
            .any(|finding| finding.contains("endpoint_small is missing"))
    );
    let extra = with_specification(
        &material,
        format!("{}theorem extra: $ 0 = 0 $;\n", flattened()),
    );
    let check = obligations_check(&parsed(&extra), &extra.frozen, Some(&base));
    assert!(
        check
            .findings
            .iter()
            .any(|finding| finding.contains("not in the frozen inventory"))
    );
    let axiom = with_specification(
        &material,
        format!("{}axiom shortcut: $ uadd 3 5 = 8 $;\n", flattened()),
    );
    let check = obligations_check(&parsed(&axiom), &axiom.frozen, Some(&base));
    assert!(
        check
            .findings
            .iter()
            .any(|finding| finding.contains("declares a required conclusion"))
    );
}

fn claim_findings(material: &Material) -> Vec<String> {
    let parsed = parsed(material);
    let (check, _) = claim_check(Some(&parsed), material);
    assert_ne!(check.verdict, Verdict::Passed, "The changed claim passed");
    check.findings
}

fn with_obligation(material: &Material, declaration: &str) -> Material {
    let mut changed = with_specification(material, flattened().replace(ENDPOINT, declaration));
    changed.frozen.obligations[0].declaration = declaration.into();
    changed
}

#[test]
fn the_claim_is_reconstructed_from_the_exact_subject_bytes() {
    let material = material();
    for declaration in [
        // A weaker postcondition: one scalar fact.
        "theorem endpoint_small (a: nat): $ uadd 3 5 = 8 $;",
        // A weaker postcondition: the folded output only.
        "theorem endpoint_small (a: nat): $ umul a (uadd 3 5) : 0 = umul a 8 : 0 $;",
        // A stronger precondition.
        "theorem endpoint_small (a: nat) (h: $ a = 0 $): $ 3 : 5 : umul a (uadd 3 5) : 0 = 3 : 5 : umul a 8 : 0 $;",
        // Swapped endpoint orientation.
        "theorem endpoint_small (a: nat): $ 3 : 5 : umul a 8 : 0 = 3 : 5 : umul a (uadd 3 5) : 0 $;",
        // Non-modular Peano arithmetic is not the I64 interpretation.
        "theorem endpoint_small (a: nat): $ 3 : 5 : a * (3 + 5) : 0 = 3 : 5 : a * 8 : 0 $;",
        // A bound variable instead of an input.
        "theorem endpoint_small {a: nat}: $ 3 : 5 : umul a (uadd 3 5) : 0 = 3 : 5 : umul a 8 : 0 $;",
    ] {
        let findings = claim_findings(&with_obligation(&material, declaration));
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("does not state the subject claim")),
            "{declaration}: {findings:?}"
        );
    }
    let mut fold = material.clone();
    fold.frozen.obligations[1].declaration = "theorem ufold_small: $ uadd 3 5 = 9 $;".into();
    assert!(
        claim_findings(&fold)
            .iter()
            .any(|finding| finding.contains("differs from the certified fold"))
    );
}

#[test]
fn changed_subjects_refuse_in_claim_reconstruction() {
    let material = material();
    let change = |before: String, after: String, certificate: &str| {
        let mut changed = material.clone();
        changed.subjects.insert(
            "small".into(),
            SubjectBytes {
                before: before.into_bytes(),
                after: after.into_bytes(),
                certificate: certificate.as_bytes().to_vec(),
            },
        );
        claim_findings(&changed)
    };
    let findings = change(
        BEFORE.to_owned(),
        after().replace("out %1\nout %2", "out %2\nout %1"),
        CERTIFICATE,
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.contains("does not state the subject claim"))
    );
    let findings = change(
        BEFORE.replace("%4 = i64.mul %0 %3", "%4 = i64.mul %0 %2"),
        after(),
        CERTIFICATE,
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.contains("does not replay"))
    );
    let findings = change(
        BEFORE.to_owned(),
        after(),
        "ngraph-cert/0 ngraph-sem/0 1 0 3 1 2 3 5 9",
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.contains("wrapping sum"))
    );
    let mut unsupported = material.clone();
    unsupported.subjects.insert(
        "small".into(),
        SubjectBytes {
            before: BEFORE.replace("i64.add", "i64.sub").into_bytes(),
            ..subject_bytes()
        },
    );
    let parsed = parsed(&unsupported);
    assert_eq!(
        claim_check(Some(&parsed), &unsupported).0.verdict,
        Verdict::Unsupported
    );
}

#[test]
fn the_graph_decoder_reads_only_the_canonical_printer_form() {
    let graph = subject::graph(BEFORE.as_bytes()).unwrap();
    assert_eq!(subject::render(&graph), BEFORE);
    assert_eq!(graph.slots, 1);
    for changed in [
        BEFORE.trim_end().to_owned(),
        BEFORE.replace("const i64 3", "const i64 +3"),
        BEFORE.replace("const i64 3", "const i64 03"),
        BEFORE.replace("%1 = const", "%2 = const"),
        BEFORE.replace("%4 = i64.mul %0 %3", "%4 = i64.mul %0 %4"),
        BEFORE.replace("out %4\n", "out %4\n# note\n"),
        BEFORE.replace("closure -", "closure  -"),
    ] {
        assert!(subject::graph(changed.as_bytes()).is_err(), "{changed:?}");
    }
    let unsupported = BEFORE.replace("i64.mul", "i64.sub");
    let error = subject::graph(unsupported.as_bytes()).unwrap_err();
    assert!(
        error
            .downcast_ref::<subject::DecodeError>()
            .unwrap()
            .unsupported
    );
    let boundary = BEFORE
        .replace("const i64 3", "const i64 9223372036854775807")
        .replace("const i64 5", "const i64 1");
    let graph = subject::graph(boundary.as_bytes()).unwrap();
    assert_eq!(graph.nodes[1], subject::Node::Constant(i64::MAX as u64));
    let folded = boundary.replace("%3 = i64.add %1 %2", "%3 = const i64 -9223372036854775808");
    let steps = subject::certificate(
        b"ngraph-cert/0 ngraph-sem/0 1 0 3 1 2 9223372036854775807 1 9223372036854775808",
    )
    .unwrap();
    subject::replay(&graph, &subject::graph(folded.as_bytes()).unwrap(), &steps).unwrap();
}

#[test]
fn the_certificate_decoder_reads_exact_fold_envelopes() {
    let steps = subject::certificate(CERTIFICATE.as_bytes()).unwrap();
    assert_eq!(steps[0].node, 3);
    assert_eq!(steps[0].claimed, 8);
    for changed in [
        "ngraph-cert/0 ngraph-sem/0 1 0 3 1 2 3 5",
        "ngraph-cert/0 ngraph-sem/0 1 0 3 1 2 3 5 8 ",
        "ngraph-cert/0 ngraph-sem/0 0",
        "ngraph-cert/0 ngraph-sem/0 65",
        "ngraph-cert/0 ngraph-sem/0 1 0 3 1 2 3 5 18446744073709551616",
        "ngraph-cert/0 ngraph-sem/1 1 0 3 1 2 3 5 8",
        "ngraph-cert/0 ngraph-sem/0  1 0 3 1 2 3 5 8",
    ] {
        assert!(
            subject::certificate(changed.as_bytes()).is_err(),
            "{changed}"
        );
    }
    let error = subject::certificate(b"ngraph-cert/0 ngraph-sem/0 1 1 3 1 2 0 0 0").unwrap_err();
    assert!(
        error
            .downcast_ref::<subject::DecodeError>()
            .unwrap()
            .unsupported
    );
    let error = subject::certificate(b"ngraph-cert/2 ngraph-sem/0 1").unwrap_err();
    assert!(
        error
            .downcast_ref::<subject::DecodeError>()
            .unwrap()
            .unsupported
    );
}

#[test]
fn subject_mutations_change_the_endpoint_terms() {
    let before = subject::graph(BEFORE.as_bytes()).unwrap();
    let after = subject::graph(after().as_bytes()).unwrap();
    let steps = subject::certificate(CERTIFICATE.as_bytes()).unwrap();
    let models = |graph: &subject::Graph| subject::outputs(graph).unwrap();
    for (original, changed) in [
        (&after, subject::mutate::reorder_outputs(&after).unwrap()),
        (
            &after,
            subject::mutate::redirect_operand(&after, None).unwrap(),
        ),
        (
            &before,
            subject::mutate::redirect_operand(&before, Some(3)).unwrap(),
        ),
        (
            &before,
            subject::mutate::consumed_bits(&before, &steps).unwrap(),
        ),
    ] {
        assert_ne!(models(original), models(&changed));
    }
    let stale = subject::mutate::stale_subject(&before).unwrap();
    assert_eq!(models(&before), models(&stale));
    assert_ne!(subject::render(&before), subject::render(&stale));
}

fn process(status: ProcessStatus, code: Option<i32>, stderr: &str) -> ProcessOutput {
    ProcessOutput {
        peak_group_rss_bytes: None,
        status,
        exit_code: code,
        termination: code.map_or(
            ProcessTermination::unknown(UnknownTermination::Unavailable),
            ProcessTermination::exit,
        ),
        stdout_utf8: Some(true),
        stderr_utf8: Some(true),
        stdout_raw: None,
        stderr_raw: None,
        stdout: String::new(),
        stderr: stderr.into(),
        elapsed_ms: 1,
    }
}

fn time(exit: Option<i32>, signal: Option<i32>) -> TimeRecord {
    TimeRecord {
        elapsed_seconds: "0.01".into(),
        peak_rss_kib: 1600,
        exit,
        signal,
    }
}

#[test]
fn checker_runs_classify_by_exit_signal_and_pinned_message() {
    use checker::classify;
    let ok = process(ProcessStatus::Success, Some(0), "");
    assert_eq!(
        classify(&ok, Some(&time(Some(0), None)), false),
        CheckerVerdict::Accepted
    );
    assert!(matches!(
        classify(&ok, None, false),
        CheckerVerdict::ToolFailure { .. }
    ));
    let noisy = process(ProcessStatus::Success, Some(0), "unexpected");
    assert!(matches!(
        classify(&noisy, Some(&time(Some(0), None)), false),
        CheckerVerdict::ToolFailure { .. }
    ));
    let sorry = process(
        ProcessStatus::Failure,
        Some(3),
        "at 4E: 'unproven' uses sorry\nerror: some theorems used sorry\n",
    );
    assert!(matches!(
        classify(&sorry, Some(&time(Some(3), None)), false),
        CheckerVerdict::Rejected {
            stage: CheckerStage::Sorry,
            ..
        }
    ));
    for (stderr, stage) in [
        ("Not a MM0B file\n\ndelimiter\n", CheckerStage::MmbHeader),
        (
            "stmt: 97B0F\ncmd: 97B0E: End\n\nproof command out of range\n\n",
            CheckerStage::MmbProof,
        ),
        (
            "stmt: 85\ncmd: null\nat wff: sort modifiers do not match\n\n",
            CheckerStage::SpecificationMatch,
        ),
        (
            "stmt: BBAAC\ncmd: BBAB7: End\nucmd: 2452: UTerm 44\n\nat uadd: unify failure at term\n\n",
            CheckerStage::ProofOrSpecification,
        ),
        ("something new\n", CheckerStage::Unknown),
    ] {
        let run = process(ProcessStatus::Failure, Some(255), stderr);
        assert_eq!(
            classify(&run, Some(&time(Some(255), None)), false),
            CheckerVerdict::Rejected {
                stage,
                message: checker_message(stderr)
            },
            "{stderr}"
        );
    }
    let limit = process(
        ProcessStatus::Failure,
        Some(255),
        "stmt: 1\ncmd: null\nat x: store overflow\n",
    );
    assert!(matches!(
        classify(&limit, Some(&time(Some(255), None)), false),
        CheckerVerdict::ResourceExhausted { .. }
    ));
    let segv = process(ProcessStatus::Failure, Some(139), "");
    assert!(matches!(
        classify(&segv, Some(&time(None, Some(11))), false),
        CheckerVerdict::ToolFailure { .. }
    ));
    assert!(matches!(
        classify(&segv, Some(&time(None, Some(11))), true),
        CheckerVerdict::ResourceExhausted { .. }
    ));
    assert!(matches!(
        classify(&segv, Some(&time(None, Some(libc::SIGXCPU))), false),
        CheckerVerdict::ResourceExhausted { .. }
    ));
    let timeout = process(ProcessStatus::Timeout, None, "");
    assert_eq!(classify(&timeout, None, false), CheckerVerdict::Timeout);
    let mismatch = process(ProcessStatus::Failure, Some(255), "Not a MM0B file\n");
    assert!(matches!(
        classify(&mismatch, Some(&time(Some(3), None)), false),
        CheckerVerdict::ToolFailure { .. }
    ));
    let usage = process(ProcessStatus::Failure, Some(1), "Incorrect args\n");
    assert!(matches!(
        classify(&usage, Some(&time(Some(1), None)), false),
        CheckerVerdict::ToolFailure { .. }
    ));
}

#[cfg(unix)]
#[test]
fn checker_messages_need_complete_utf8_captures() -> Result<()> {
    let shell = crate::validation::find_tool("sh").context("The control shell is absent")?;
    let limit = crate::process::OUTPUT_LIMIT;
    for (tail, rejection) in [
        (String::new(), true),
        ("printf '\\357\\277\\275'".into(), true),
        (format!("printf %{limit}s x"), true),
        (
            format!("printf %{}s x >&2", limit - b"Not a MM0B file\n".len()),
            true,
        ),
        (format!("printf %{}s x", limit + 1), false),
        (format!("printf %{}s x >&2", limit + 1), false),
        ("printf '\\377'".into(), false),
        ("printf '\\377' >&2".into(), false),
    ] {
        let mut command = std::process::Command::new(&shell);
        command
            .arg("-c")
            .arg(format!("printf 'Not a MM0B file\\n' >&2; {tail}\nexit 255"));
        let observed =
            crate::process::run_command(&mut command, std::time::Duration::from_secs(30))?;
        let decoded: ProcessOutput = serde_json::from_slice(&serde_json::to_vec(&observed)?)?;
        let verdict = checker::classify(&decoded, Some(&time(Some(255), None)), false);
        if rejection {
            assert!(
                matches!(
                    verdict,
                    CheckerVerdict::Rejected {
                        stage: CheckerStage::MmbHeader,
                        ..
                    }
                ),
                "{tail}: {verdict:?}"
            );
        } else {
            assert!(
                matches!(verdict, CheckerVerdict::ToolFailure { .. }),
                "{tail}: {verdict:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn unknown_checker_encoding_cannot_qualify_a_result() {
    for code in [0, 255] {
        let original = process(
            if code == 0 {
                ProcessStatus::Success
            } else {
                ProcessStatus::Failure
            },
            Some(code),
            if code == 0 { "" } else { "Not a MM0B file\n" },
        );
        for stdout in [false, true] {
            let mut observed = original.clone();
            if stdout {
                observed.stdout_utf8 = None;
            } else {
                observed.stderr_utf8 = None;
            }
            assert!(matches!(
                checker::classify(&observed, Some(&time(Some(code), None)), false),
                CheckerVerdict::ToolFailure { .. }
            ));
            for (status, expected) in [
                (ProcessStatus::Timeout, CheckerVerdict::Timeout),
                (ProcessStatus::StorageLimit, CheckerVerdict::StorageLimit),
            ] {
                observed.status = status;
                assert_eq!(checker::classify(&observed, None, false), expected);
            }
        }
    }
}

fn checker_message(stderr: &str) -> String {
    stderr
        .lines()
        .find(|line| {
            !line.is_empty()
                && !line.starts_with("stmt: ")
                && !line.starts_with("cmd: ")
                && !line.starts_with("ucmd: ")
        })
        .map(|line| {
            line.split_once(": ")
                .filter(|_| line.starts_with("at "))
                .map_or(line, |(_, rest)| rest)
        })
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn the_time_record_separates_exit_codes_and_signals() {
    assert_eq!(
        checker::parse_time("Command exited with non-zero status 3\n0.00 1068 3\n"),
        Some(time_record("0.00", 1068, Some(3), None))
    );
    assert_eq!(
        checker::parse_time("Command terminated by signal 11\n0.00 300 0\n"),
        Some(time_record("0.00", 300, None, Some(11)))
    );
    assert_eq!(checker::parse_time(""), None);
    assert_eq!(checker::parse_time("garbage\n"), None);
}

fn time_record(elapsed: &str, rss: u64, exit: Option<i32>, signal: Option<i32>) -> TimeRecord {
    TimeRecord {
        elapsed_seconds: elapsed.into(),
        peak_rss_kib: rss,
        exit,
        signal,
    }
}

#[test]
fn every_pinned_checker_message_has_one_stage() {
    assert_eq!(
        checker::message_stage("Not a MM0B file"),
        CheckerStage::MmbHeader
    );
    assert_eq!(
        checker::message_stage("expression mismatch"),
        CheckerStage::SpecificationMatch
    );
    assert_eq!(
        checker::message_stage("type mismatch"),
        CheckerStage::ProofOrSpecification
    );
    assert_eq!(
        checker::message_stage("stack underflow"),
        CheckerStage::MmbProof
    );
    assert_eq!(checker::message_stage("new message"), CheckerStage::Unknown);
}

fn evaluation(verdicts: &[(Stage, Verdict)]) -> Evaluation {
    Evaluation {
        checks: verdicts
            .iter()
            .map(|(stage, verdict)| Check::with(*stage, *verdict, "detail"))
            .collect(),
        claims: Vec::new(),
        inventory: Value::Null,
        run: None,
    }
}

const STAGES: [Stage; 13] = [
    Stage::Request,
    Stage::CheckerProfile,
    Stage::CheckerIdentity,
    Stage::SpecificationParse,
    Stage::AssumptionPolicy,
    Stage::Definitions,
    Stage::Interpretation,
    Stage::Obligations,
    Stage::ClaimReconstruction,
    Stage::TheoryAuthentication,
    Stage::SpecificationIdentity,
    Stage::SubjectIdentity,
    Stage::LogicalCheck,
];

fn all_passed_except(changes: &[(Stage, Verdict)]) -> Evaluation {
    evaluation(
        &STAGES
            .iter()
            .map(|stage| {
                changes
                    .iter()
                    .find(|(changed, _)| changed == stage)
                    .copied()
                    .unwrap_or((*stage, Verdict::Passed))
            })
            .collect::<Vec<_>>(),
    )
}

#[test]
fn only_complete_fresh_success_with_controls_is_accepted() {
    let passed = all_passed_except(&[]);
    assert_eq!(admission(&passed, true, false), (Admission::Accepted, None));
    assert_eq!(
        admission(&passed, false, false),
        (Admission::InvalidControlFailure, None)
    );
    assert_eq!(
        admission(&passed, true, true),
        (Admission::CheckerDisagreement, Some(Stage::LogicalCheck))
    );
    for (verdict, class) in [
        (Verdict::Timeout, Admission::Timeout),
        (Verdict::ResourceExhausted, Admission::ResourceExhausted),
        (Verdict::StorageLimit, Admission::StorageLimit),
        (Verdict::ToolFailure, Admission::ToolFailure),
        (Verdict::Unavailable, Admission::Unavailable),
        (Verdict::Unsupported, Admission::Unsupported),
        (Verdict::Refused, Admission::Refused),
    ] {
        let changed = all_passed_except(&[(Stage::LogicalCheck, verdict)]);
        assert_eq!(
            admission(&changed, true, false),
            (class, Some(Stage::LogicalCheck))
        );
        assert_ne!(class.outcome(), Outcome::Pass);
    }
    // A semantic refusal precedes a later digest refusal in the reported stage.
    let both = all_passed_except(&[
        (Stage::SpecificationIdentity, Verdict::Refused),
        (Stage::AssumptionPolicy, Verdict::Refused),
    ]);
    assert_eq!(
        admission(&both, true, false),
        (Admission::Refused, Some(Stage::AssumptionPolicy))
    );
    // A missing stage cannot count as success.
    let mut partial = all_passed_except(&[]);
    partial
        .checks
        .retain(|check| check.stage != Stage::TheoryAuthentication);
    assert_eq!(
        admission(&partial, true, false),
        (Admission::Unavailable, None)
    );
}

#[test]
fn identity_resource_limits_do_not_become_unavailable() {
    for (verdict, class) in [
        (Verdict::Timeout, Admission::Timeout),
        (Verdict::StorageLimit, Admission::StorageLimit),
    ] {
        let stopped = all_passed_except(&[
            (Stage::CheckerIdentity, verdict),
            (Stage::AssumptionPolicy, Verdict::Unavailable),
            (Stage::Definitions, Verdict::Unavailable),
            (Stage::Obligations, Verdict::Unavailable),
            (Stage::TheoryAuthentication, Verdict::Unavailable),
            (Stage::LogicalCheck, Verdict::Unavailable),
        ]);
        assert_eq!(
            admission(&stopped, false, false),
            (class, Some(Stage::CheckerIdentity))
        );
        for (verdict, class) in [
            (Verdict::Refused, Admission::Refused),
            (Verdict::Unsupported, Admission::Unsupported),
        ] {
            let mut invalid = stopped.clone();
            invalid
                .checks
                .iter_mut()
                .find(|check| check.stage == Stage::Request)
                .unwrap()
                .verdict = verdict;
            assert_eq!(
                admission(&invalid, false, false),
                (class, Some(Stage::Request))
            );
        }
    }
}

#[test]
fn the_frozen_checker_settings_must_equal_the_qualified_profile() {
    let pins = checker::pins().unwrap();
    let material = material();
    assert_eq!(
        checker_profile_check(&material.frozen.checker, &pins).verdict,
        Verdict::Passed
    );
    let changes: [fn(&mut CheckerRequest); 5] = [
        |request: &mut CheckerRequest| request.defines = vec!["NO_PARSER".into()],
        |request: &mut CheckerRequest| request.defines = vec!["HIGHWATER".into()],
        |request: &mut CheckerRequest| request.flags = vec!["-O0".into()],
        |request: &mut CheckerRequest| request.parser_enabled = false,
        |request: &mut CheckerRequest| request.profile = "mm0-c-bare-v1".into(),
    ];
    for change in changes {
        let mut request = material.frozen.checker.clone();
        change(&mut request);
        assert_eq!(
            checker_profile_check(&request, &pins).verdict,
            Verdict::Refused
        );
    }
}

#[test]
fn the_request_check_needs_a_frozen_endpoint_inventory() {
    let pins = checker::pins().unwrap();
    let mut material = material();
    material.frozen.specification.imports = vec!["peano_hex.mm0".into(), "peano.mm0".into()];
    assert_eq!(request_check(&material, &pins).verdict, Verdict::Passed);
    let mut empty = material.clone();
    empty.frozen.obligations.clear();
    assert_eq!(request_check(&empty, &pins).verdict, Verdict::Refused);
    let mut lemma_only = material.clone();
    lemma_only
        .frozen
        .obligations
        .retain(|obligation| obligation.role == Role::Lemma);
    assert_eq!(request_check(&lemma_only, &pins).verdict, Verdict::Refused);
    let mut profile = material.clone();
    profile.frozen.obligation_profile = "other".into();
    assert_eq!(request_check(&profile, &pins).verdict, Verdict::Unsupported);
    let mut import = material.clone();
    import.frozen.specification.imports = vec!["other.mm0".into()];
    assert_eq!(request_check(&import, &pins).verdict, Verdict::Refused);
    let mut axiom = material.clone();
    axiom
        .frozen
        .approved_axioms
        .push("theorem t: $ 0 = 0 $;".into());
    assert_eq!(request_check(&axiom, &pins).verdict, Verdict::Refused);
}

#[test]
fn a_request_rejects_unknown_fields() {
    let text = r#"{"schema": 1, "kind": "compiler-lab-mm0-certificate-request", "frozen": {}, "presented": {}, "extra": 1}"#;
    assert!(serde_json::from_str::<Request>(text).is_err());
}

#[test]
fn the_assessment_names_the_pinned_identities() {
    let assessment: Value = serde_json::from_str(include_str!("assessment.json")).unwrap();
    let manifest: Value = serde_json::from_str(include_str!("controls/manifest.json")).unwrap();
    let pins = checker::pins().unwrap();
    assert_eq!(
        assessment["identities"]["checker_sha256"],
        pins.checker.binary_sha256["x86_64-linux"].as_str()
    );
    assert_eq!(
        assessment["identities"]["producer_sha256"],
        manifest["producer"]["binary_sha256"]
    );
    assert_eq!(assessment["profile"], pins.profile.as_str());
    assert_eq!(
        assessment["recommendation"]["decision"],
        "continue-experimental-stop-expansion"
    );
}

#[test]
fn input_growth_stops_at_the_byte_limit() -> Result<()> {
    use std::io::{Seek, Write};

    let directory = tempfile::tempdir()?;
    for appended in [3, 1024] {
        let path = directory.path().join(format!("input-{appended}"));
        fs::write(&path, b"12345")?;
        let mut file = fs::File::open(&path)?;
        let capacity = file.metadata()?.len() as usize;
        fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(&vec![b' '; appended])?;
        let result = bounded_contents(&mut file, capacity, 8);
        if appended == 3 {
            assert_eq!(result?, b"12345   ");
            assert_eq!(file.stream_position()?, 8);
        } else {
            assert!(result.is_err());
            assert_eq!(file.stream_position()?, 9);
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn input_fifos_need_no_writer() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::FileTypeExt;
    use std::process::Command;
    use std::time::Duration;

    const CONTROL_PATH: &str = "COMPILER_LAB_MM0_INPUT_FIFO_TEST_PATH";
    if let Some(path) = std::env::var_os(CONTROL_PATH) {
        let path = PathBuf::from(path);
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_fifo());
        let error = read_bounded(&path, 8, "MM0 input").unwrap_err();
        assert_eq!(Outcome::from_error(&error), Outcome::HarnessError);
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let fifo = directory.path().join("input");
    let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: The path has a valid NUL-terminated buffer for this call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let output = crate::process::run_command(
        Command::new(std::env::current_exe().unwrap())
            .env(CONTROL_PATH, &fifo)
            .args([
                "--exact",
                "validation::mm0_certificate::tests::input_fifos_need_no_writer",
                "--nocapture",
            ]),
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(output.status, ProcessStatus::Success, "{output:?}");
    assert_eq!(output.exit_code, Some(0));
}

#[cfg(unix)]
#[test]
fn regular_input_aliases_preserve_their_bytes() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("proof.mmb");
    let alias = directory.path().join("alias.mmb");
    fs::write(&path, b"MM0B")?;
    std::os::unix::fs::symlink(&path, &alias)?;
    assert_eq!(read_bounded(&alias, 4, "MMB proof")?, b"MM0B");
    Ok(())
}

#[test]
fn a_truncated_proof_ends_inside_its_statement_stream() {
    for name in ["different.mmb", "oracle.mmb", "sorry.mmb"] {
        let proof = controls::fixture(name).unwrap();
        let start = u32::from_le_bytes(proof[24..28].try_into().unwrap()) as usize;
        let index = u64::from_le_bytes(proof[32..40].try_into().unwrap()) as usize;
        let end = controls::stream_end(proof).unwrap();
        assert_eq!(proof[end], 0, "{name}");
        assert!(end < index, "{name}: the index follows the stream");
        let cut = controls::truncated(proof).len();
        assert!(start < cut && cut < end, "{name}: {start} < {cut} < {end}");
    }
    assert_eq!(controls::truncated(b"short").len(), 2);
}
