//! JSON parsing tests: `Json::parse`, `get`, `as_str`, `as_u64`.
use svcctl::json::Json;

fn ok(text: &str) -> Json {
    Json::parse(text).unwrap_or_else(|e| panic!("parse({text:?}) failed: {e}"))
}

fn err(text: &str) {
    assert!(Json::parse(text).is_err(), "parse({text:?}) must be an error");
}

fn deep_array(depth: usize) -> String {
    format!("{}1{}", "[".repeat(depth), "]".repeat(depth))
}

#[test]
fn scalars() {
    assert_eq!(ok("null"), Json::Null);
    assert_eq!(ok("true"), Json::Bool(true));
    assert_eq!(ok("false"), Json::Bool(false));
    assert_eq!(ok("0"), Json::Int(0));
    assert_eq!(ok("42"), Json::Int(42));
    assert_eq!(ok("-17"), Json::Signed(-17));
    assert_eq!(ok(r#""hello""#), Json::Str("hello".into()));
    assert_eq!(ok(r#""""#), Json::Str(String::new()));
}

#[test]
fn numbers_float_and_exp() {
    assert_eq!(ok("3.25"), Json::Num(3.25));
    assert_eq!(ok("-0.5"), Json::Num(-0.5));
    assert_eq!(ok("0.0"), Json::Num(0.0));
    assert_eq!(ok("1e2"), Json::Num(100.0));
    assert_eq!(ok("1E2"), Json::Num(100.0));
    assert_eq!(ok("1.5e-3"), Json::Num(0.0015));
    assert_eq!(ok("2e+4"), Json::Num(20000.0));
    assert_eq!(ok("-1.25E+2"), Json::Num(-125.0));
    // `-0` is a negative integer by notation
    assert_eq!(ok("-0"), Json::Signed(0));
}

#[test]
fn numbers_int_bounds_and_overflow() {
    assert_eq!(ok("9223372036854775807"), Json::Int(i64::MAX as u64));
    assert_eq!(ok("18446744073709551615"), Json::Int(u64::MAX));
    assert_eq!(ok("-9223372036854775808"), Json::Signed(i64::MIN));
    // u64/i64 overflow → Num
    assert_eq!(ok("18446744073709551616"), Json::Num(1.8446744073709552e19));
    assert_eq!(ok("-9223372036854775809"), Json::Num(-9.223372036854776e18));
    assert_eq!(ok("99999999999999999999999999"), Json::Num(1e26));
}

#[test]
fn numbers_grammar_errors() {
    for bad in [
        "01", "-01", "00", "1.", "+1", "NaN", "Infinity", "-Infinity", ".5", "1e", "1e+", "1e-",
        "-", "--1", "0x10", "1..2", "1.2.3", "1a", "1 e2",
    ] {
        err(bad);
    }
}

#[test]
fn arrays_and_objects() {
    assert_eq!(ok("[]"), Json::Arr(vec![]));
    assert_eq!(ok("{}"), Json::Obj(vec![]));
    assert_eq!(
        ok("[1, 2, 3]"),
        Json::Arr(vec![Json::Int(1), Json::Int(2), Json::Int(3)])
    );
    assert_eq!(
        ok(r#"{"a":1,"b":[true,null,"x"]}"#),
        Json::Obj(vec![
            (
                "a".into(),
                Json::Int(1)
            ),
            (
                "b".into(),
                Json::Arr(vec![Json::Bool(true), Json::Null, Json::Str("x".into())])
            ),
        ])
    );
    assert_eq!(
        ok(r#"{"a":{"b":{"c":[]}}}"#).get("a").unwrap().get("b").unwrap().get("c"),
        Some(&Json::Arr(vec![]))
    );
}

#[test]
fn whitespace_around() {
    assert_eq!(ok(" \t\r\n 42 \n"), Json::Int(42));
    assert_eq!(ok("[ 1 ,\t2\n]"), Json::Arr(vec![Json::Int(1), Json::Int(2)]));
    assert_eq!(
        ok("{\n \"a\" \r:\t1 }"),
        Json::Obj(vec![("a".into(), Json::Int(1))])
    );
    // vertical tab / form feed are not JSON whitespace
    err("\u{b}1");
    err("\u{c}1");
}

#[test]
fn string_escapes() {
    assert_eq!(ok(r#""\"""#), Json::Str("\"".into()));
    assert_eq!(ok(r#""\\""#), Json::Str("\\".into()));
    assert_eq!(ok(r#""\/""#), Json::Str("/".into()));
    assert_eq!(ok(r#""\b""#), Json::Str("\u{8}".into()));
    assert_eq!(ok(r#""\f""#), Json::Str("\u{c}".into()));
    assert_eq!(ok(r#""\n""#), Json::Str("\n".into()));
    assert_eq!(ok(r#""\r""#), Json::Str("\r".into()));
    assert_eq!(ok(r#""\t""#), Json::Str("\t".into()));
    assert_eq!(
        ok(r#""a\"b\\c\/d\b\f\n\r\t""#),
        Json::Str("a\"b\\c/d\u{8}\u{c}\n\r\t".into())
    );
    assert_eq!(ok(r#""A""#), Json::Str("A".into()));
    assert_eq!(ok(r#""é""#), Json::Str("é".into()));
    assert_eq!(ok(r#""€""#), Json::Str("€".into()));
    assert_eq!(ok(r#""\u0000\u001f""#), Json::Str("\u{0}\u{1f}".into()));
}

#[test]
fn string_surrogate_pairs() {
    assert_eq!(ok(r#""\uD83D\uDE00""#), Json::Str("😀".into())); // 😀
    assert_eq!(ok(r#""\uD83D\uDE00x""#), Json::Str("😀x".into()));
    assert_eq!(ok(r#""\ud834\udd1e""#), Json::Str("𝄞".into())); // 𝄞, lowercase hex
    assert_eq!(ok(r#""\uD800\uDC00""#), Json::Str("\u{10000}".into()));
    assert_eq!(ok(r#""\uDBFF\uDFFF""#), Json::Str("\u{10FFFF}".into()));
}

#[test]
fn string_surrogate_errors() {
    err(r#""\uD83D""#); // lone high
    err(r#""\uDE00""#); // lone low
    err(r#""\uD83Dx""#); // high not before \u
    err(r#""\uD83D\n""#); // high before another escape
    err(r#""\uD83D\u0041""#); // high + non-surrogate
    err(r#""\uD83D\uD83D""#); // high + high
    err(r#""\uDC00\uDC00""#); // low + low
    err(r#""x\uDFFF""#);
}

#[test]
fn string_errors() {
    err(r#""\x""#); // unknown escape
    err(r#""\u12G4""#); // not hex
    err(r#""\u123""#); // short \u (a quote is not hex)
    err(r#""\u""#);
    err("\"abc"); // truncated
    err("\"");
    err("\"a\\"); // truncated escape
    // control characters inside a string without escape are an error
    err("\"a\nb\"");
    err("\"a\tb\"");
    err("\"a\u{1}b\"");
    err("\"a\u{0}b\"");
    err("'single quotes'");
}

#[test]
fn cyrillic_raw_and_escaped() {
    assert_eq!(ok("\"Γεια, κόσμε!\""), Json::Str("Γεια, κόσμε!".into()));
    assert_eq!(ok(r#""\u0393\u03B5\u03B9\u03B1""#), Json::Str("Γεια".into()));
    assert_eq!(
        ok(r#"{"όνομα":"τιμή","πόλη":"x"}"#).get("όνομα"),
        Some(&Json::Str("τιμή".into()))
    );
}

#[test]
fn depth_64_ok_65_err() {
    assert!(Json::parse(&deep_array(64)).is_ok());
    err(&deep_array(65));
    err(&deep_array(100));
    // nesting through objects counts the same way
    let mut obj = "\"v\"".to_string();
    for _ in 0..64 {
        obj = format!("{{\"a\":{obj}}}");
    }
    assert!(Json::parse(&obj).is_ok());
    let obj65 = format!("{{\"a\":{obj}}}");
    err(&obj65);
    // mixed nesting of exactly 64 is ok, 65 is an error
    let mut mixed = "1".to_string();
    for _ in 0..32 {
        mixed = format!("[{mixed}]");
        mixed = format!("{{\"a\":{mixed}}}");
    }
    assert!(Json::parse(&mixed).is_ok());
    err(&format!("[{mixed}]"));
}

#[test]
fn truncated_inputs() {
    for bad in [
        "", " ", "\n\t", "[", "[1", "[1,", "{\"a\"", "{\"a\":", "{\"a\":1", "{\"a\":1,", "{", "tru",
        "fals", "nul", "\"", "\"ab\\u1", "-", "1e", "1.",
    ] {
        err(bad);
    }
    err("tru");
    err("nul");
    err("fals");
}

#[test]
fn trailing_garbage() {
    for bad in ["1 2", "{}x", "true false", "null null", "[]]", "\"a\" \"b\"", "1,", "1]", "{}}"] {
        err(bad);
    }
}

#[test]
fn structural_errors() {
    for bad in [
        "[1,]", "[,1]", "[1 2]", "[1,,2]", "{a:1}", "{\"a\" 1}", "{\"a\":1 \"b\":2}",
        "{\"a\":1,}", "{,\"a\":1}", "{\"a\":}", "{:1}", "]", "}", ",", ":", "[}", "{]",
    ] {
        err(bad);
    }
}

#[test]
fn literals() {
    err("True");
    err("TRUE");
    err("nulL");
    err("falsey");
    err("nulll");
    err("truee");
    assert_eq!(ok("[true,false,null]"), Json::Arr(vec![Json::Bool(true), Json::Bool(false), Json::Null]));
}

#[test]
fn duplicate_keys_first_wins_in_get() {
    let v = ok(r#"{"a":1,"a":2,"b":3,"a":4}"#);
    assert_eq!(v.get("a"), Some(&Json::Int(1)));
    assert_eq!(v.get("b"), Some(&Json::Int(3)));
    // the parser does not merge duplicates: all pairs are kept in order
    assert_eq!(
        v,
        Json::Obj(vec![
            ("a".into(), Json::Int(1)),
            ("a".into(), Json::Int(2)),
            ("b".into(), Json::Int(3)),
            ("a".into(), Json::Int(4)),
        ])
    );
}

#[test]
fn get_semantics() {
    let v = ok(r#"{"a":{"b":2},"c":[1]}"#);
    assert_eq!(v.get("a").and_then(|x| x.get("b")), Some(&Json::Int(2)));
    assert_eq!(v.get("missing"), None);
    assert_eq!(v.get(""), None);
    // get on a non-object is None
    assert_eq!(Json::Int(1).get("a"), None);
    assert_eq!(Json::Null.get("a"), None);
    assert_eq!(Json::Arr(vec![Json::Int(1)]).get("0"), None);
    assert_eq!(Json::Str("x".into()).get("x"), None);
    assert_eq!(Json::Obj(vec![]).get("a"), None);
}

#[test]
fn as_str_semantics() {
    assert_eq!(Json::Str("hi".into()).as_str(), Some("hi"));
    assert_eq!(ok(r#""hi""#).as_str(), Some("hi"));
    assert_eq!(Json::Int(1).as_str(), None);
    assert_eq!(Json::Bool(true).as_str(), None);
    assert_eq!(Json::Null.as_str(), None);
    assert_eq!(Json::Arr(vec![]).as_str(), None);
    assert_eq!(Json::Obj(vec![]).as_str(), None);
}

#[test]
fn as_u64_semantics() {
    assert_eq!(Json::Int(42).as_u64(), Some(42));
    assert_eq!(Json::Int(u64::MAX).as_u64(), Some(u64::MAX));
    assert_eq!(Json::Signed(7).as_u64(), Some(7));
    assert_eq!(Json::Signed(0).as_u64(), Some(0));
    assert_eq!(Json::Signed(-1).as_u64(), None);
    assert_eq!(Json::Signed(i64::MIN).as_u64(), None);
    assert_eq!(Json::Num(42.0).as_u64(), None);
    assert_eq!(Json::Str("42".into()).as_u64(), None);
    assert_eq!(Json::Bool(true).as_u64(), None);
    assert_eq!(Json::Null.as_u64(), None);
    // end-to-end case from mcp.rs: tail from a parsed request
    let msg = ok(r#"{"params":{"arguments":{"tail":150}}}"#);
    let tail = msg.get("params").and_then(|p| p.get("arguments")).and_then(|a| a.get("tail")).and_then(Json::as_u64);
    assert_eq!(tail, Some(150));
}

#[test]
fn round_trip() {
    let values = vec![
        Json::Null,
        Json::Bool(true),
        Json::Bool(false),
        Json::Int(0),
        Json::Int(123456),
        Json::Int(u64::MAX),
        Json::Signed(-32700),
        Json::Signed(i64::MIN),
        Json::Num(0.0),
        Json::Num(1.5),
        Json::Num(-2.5),
        Json::Str(String::new()),
        Json::Str("plain".into()),
        Json::Str("Γεια, \"κόσμε\"!\n\t\\".into()),
        Json::Str("😀 𝄞".into()),
        Json::Str("\u{0}\u{1f}".into()),
        Json::Arr(vec![]),
        Json::Obj(vec![]),
        Json::Arr(vec![Json::Int(1), Json::Str("x".into()), Json::Null]),
        Json::Obj(vec![
            ("κλειδί".into(), Json::Int(1)),
            ("nested".into(), Json::Arr(vec![Json::Bool(false)])),
        ]),
    ];
    for v in &values {
        let rendered = v.render();
        // Num renders with one decimal — exact for integers with a decimal part.
        assert_eq!(&ok(&rendered), v, "round-trip failed for {v:?} via {rendered}");
    }
}

#[test]
fn round_trip_from_text() {
    for text in [
        "null",
        "[1,2.5,true,null,{\"k\":\"v\"}]",
        "{\"a\":[{\"b\":[]},{}],\"c\":\"γραμμή\\nwith escape\"}",
        "-9223372036854775808",
        "18446744073709551615",
    ] {
        let v = ok(text);
        assert_eq!(ok(&v.render()), v);
    }
}

#[test]
fn no_panic_on_any_prefix_or_junk() {
    let doc = "{\"key\":[1,-2.5e10,true,null,\"s\\uD83D\\uDE00\\n\",{\"x\":[]}],\"ω\":\"y\"}";
    // every truncated prefix: either Ok or Err, never a panic
    let mut end = 0;
    for (i, _) in doc.char_indices() {
        end = i;
        let _ = Json::parse(&doc[..i]);
    }
    let _ = Json::parse(&doc[..=end]);
    for junk in ["\u{0}", "\u{fffd}{", "[[[[", "\"\\uD800\\u\"", "{''''}", "\u{10FFFF}", "123456789".repeat(200).as_str()] {
        let _ = Json::parse(junk);
    }
}

#[test]
fn deep_but_valid_content() {
    // 64 levels with an object at the bottom
    let mut text = "{\"deep\":true}".to_string();
    for _ in 0..63 {
        text = format!("[{text}]");
    }
    assert!(Json::parse(&text).is_ok());
    err(&format!("[{text}]"));
}
