// SPDX-License-Identifier: MIT
use super::*;
use nitro_xml_opc::xml::parse_xml_str;

fn t(s: &str) -> Node {
    Node::Text {
        text: s.into(),
        normal: false,
    }
}

const M_NS: &str = r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;

fn plain(_: bool) -> String {
    String::new()
}

/// Write `expr` as OMML, read it back.
fn through_omml(expr: &[Node], display: bool) -> OmmlRead {
    let xml = to_omml(expr, display, &plain);
    let xml = xml.replacen("<m:oMath", &format!("<m:oMath {M_NS}"), 1);
    let xml = if display {
        xml.replacen(&format!("<m:oMath {M_NS}"), "<m:oMath", 1)
            .replacen("<m:oMathPara", &format!("<m:oMathPara {M_NS}"), 1)
    } else {
        xml
    };
    let doc = parse_xml_str(&xml).expect("omml parses");
    from_omml(&doc.root)
}

// Catches: the quadratic formula (the gallery's first equation) building up wrong: the numerator losing its outer
// parentheses only, the radical taking the wrong operand, or `2a` splitting.
#[test]
fn catches_quadratic_formula_built_wrong() {
    let e = parse_linear("x=(-b±√(b^2-4ac))/2a");
    assert_eq!(
        e,
        vec![
            t("x="),
            Node::Frac {
                kind: FracKind::Bar,
                num: vec![
                    t("-b±"),
                    Node::Rad {
                        deg: None,
                        body: vec![
                            Node::Script {
                                base: vec![t("b")],
                                sub: None,
                                sup: Some(vec![t("2")]),
                            },
                            t("-4ac"),
                        ],
                    },
                ],
                den: vec![t("2a")],
            },
        ]
    );
}

// Catches: the structures people type most (scripts, sums with limits, integrals, roots with a degree, matrices,
// functions with a limit under them, accents, binomials) not building, or not coming back from their own linear text
// and OMML unchanged.
#[test]
fn catches_linear_and_omml_round_trips_changing_the_equation() {
    for src in [
        "x=(-b±√(b^2-4ac))/2a",
        "A=πr^2",
        "(x+a)^n=∑_(k=0)^n▒(n¦k) x^k a^(n-k)",
        "∫_0^1▒〖f(x)dx〗",
        "√(3&x+1)",
        "∛8=2",
        "f(x)=a_0+∑_(n=1)^∞▒(a_n cos⁡〖nπx/L〗+b_n sin⁡〖nπx/L〗)",
        "■(a&b@c&d)",
        "[■(1&0@0&1)]",
        "lim┬(n→∞)⁡〖(1+1/n)^n〗=e",
        "x̂+y̅",
        "e^(iπ)+1=0",
        "|x|≥0",
        "{x│x>0}",
        "\"if \"x>0",
        "a_i^2",
        "█(x+y=1@x-y=3)",
        "▭(E=mc^2)",
        "1.5x",
        "sin⁡θ",
    ] {
        let e = parse_linear(src);
        let back = to_linear(&e);
        assert_eq!(
            parse_linear(&back),
            e,
            "linear round trip for {src}: {back}"
        );
        for display in [false, true] {
            let read = through_omml(&e, display);
            assert!(read.lossless, "{src}");
            assert_eq!(read.display, display);
            assert_eq!(read.expr, e, "omml round trip for {src}");
        }
    }
}

// Catches: `\name` symbols not turning into their characters (or eating the following letter), and an unknown name or
// an escaped structure character becoming math.
#[test]
fn catches_control_words_and_escapes() {
    assert_eq!(parse_linear("\\alpha +\\beta"), vec![t("α+β")]);
    assert_eq!(parse_linear("a\\le b"), vec![t("a≤b")]);
    assert_eq!(parse_linear("\\foo"), vec![t("\\foo")]);
    assert_eq!(parse_linear("a\\/b"), vec![t("a/b")]);
    assert_eq!(to_linear(&[t("a/b")]), "a\\/b");
    assert_eq!(control_word("sum"), Some("∑"));
    assert_eq!(control_word("nope"), None);
}

// Catches: half-typed input (an open bracket, a trailing `^` or `/`) panicking or losing what was typed, and very
// deep nesting overflowing the stack.
#[test]
fn catches_half_typed_and_hostile_input() {
    for src in [
        "(", "x^", "a/", "√", "∑_", "■(", "))", "x^^2", "/2", "\"open", "a¦", "┬x", "\u{302}",
    ] {
        let e = parse_linear(src);
        let _ = to_linear(&e);
        let _ = to_mathml(&e, false);
    }
    assert_eq!(
        parse_linear("(a+b"),
        vec![Node::Delim {
            open: "(".into(),
            close: ")".into(),
            items: vec![vec![t("a+b")]]
        }]
    );
    let deep = "(".repeat(5000) + "x";
    let e = parse_linear(&deep);
    let _ = to_linear(&e);
    let _ = to_mathml(&e, true);
    let _ = to_omml(&e, true, &plain);
    for deep in [
        "x^".repeat(3000) + "2",
        "a/".repeat(3000) + "b",
        "x".to_owned() + &"\u{302}".repeat(3000),
    ] {
        let e = parse_linear(&deep);
        let _ = to_mathml(&e, false);
        let _ = to_linear(&e);
        let _ = to_omml(&e, false, &plain);
    }
}

// Catches: OMML from Office (defaults left out, a14 wrapper, run properties, hidden degree, an element the model
// lacks) read wrong, or read as lossless when rewriting it would change the equation.
#[test]
fn catches_office_omml_read_wrong() {
    let xml = format!(
        r#"<a14:m xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><m:oMathPara {M_NS}><m:oMathParaPr><m:jc m:val="centerGroup"/></m:oMathParaPr><m:oMath><m:r><a:rPr lang="en-US" i="1"><a:latin typeface="Cambria Math"/></a:rPr><m:t>A</m:t></m:r><m:r><a:rPr lang="en-US" i="1"/><m:t>=</m:t></m:r><m:r><m:t>π</m:t></m:r><m:sSup><m:sSupPr><m:ctrlPr><a:rPr i="1"/></m:ctrlPr></m:sSupPr><m:e><m:r><m:t>r</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup><m:rad><m:radPr><m:degHide/></m:radPr><m:deg/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad><m:nary><m:naryPr><m:supHide m:val="1"/></m:naryPr><m:sub><m:r><m:t>0</m:t></m:r></m:sub><m:sup/><m:e><m:r><m:t>y</m:t></m:r></m:e></m:nary></m:oMath></m:oMathPara></a14:m>"#
    );
    let doc = parse_xml_str(&xml).expect("parses");
    let read = from_omml(&doc.root);
    assert!(read.display && read.lossless);
    assert_eq!(
        read.expr,
        vec![
            t("A=π"),
            Node::Script {
                base: vec![t("r")],
                sub: None,
                sup: Some(vec![t("2")])
            },
            Node::Rad {
                deg: None,
                body: vec![t("x")]
            },
            Node::Nary {
                chr: '∫',
                under_over: false,
                sub: Some(vec![t("0")]),
                sup: None,
                body: vec![t("y")]
            },
        ]
    );
    assert_eq!(to_linear(&read.expr), "A=π r^2√x∫_0▒y");
    let pre = format!(
        r#"<m:oMath {M_NS}><m:sPre><m:sub><m:r><m:t>1</m:t></m:r></m:sub><m:sup/><m:e><m:r><m:t>F</m:t></m:r></m:e></m:sPre></m:oMath>"#
    );
    let doc = parse_xml_str(&pre).expect("parses");
    let read = from_omml(&doc.root);
    assert!(!read.lossless);
    assert_eq!(read.expr, vec![t("1F")]);
}

// Catches: the painted equation using the wrong MathML (fractions not stacked, letters not italic tokens, sums with
// limits beside them in a displayed equation, accents as combining characters the browser draws apart).
#[test]
fn catches_mathml_shapes() {
    let m = to_mathml(&parse_linear("x=(-b±√(b^2-4ac))/2a"), true);
    assert_eq!(
        m,
        r#"<math xmlns="http://www.w3.org/1998/Math/MathML" displaystyle="true"><mrow><mi>x</mi><mo>=</mo><mfrac><mrow><mo>-</mo><mi>b</mi><mo>±</mo><msqrt><mrow><msup><mi>b</mi><mn>2</mn></msup><mo>-</mo><mn>4</mn><mi>a</mi><mi>c</mi></mrow></msqrt></mrow><mrow><mn>2</mn><mi>a</mi></mrow></mfrac></mrow></math>"#
    );
    let s = to_mathml(&parse_linear("∑_(i=1)^n▒i"), false);
    assert!(s.contains(r#"<munderover><mo largeop="true">∑</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n</mi></munderover>"#), "{s}");
    let a = to_mathml(&parse_linear("x̂"), false);
    assert!(
        a.contains(r#"<mover accent="true"><mi>x</mi><mo>^</mo></mover>"#),
        "{a}"
    );
    let f = to_mathml(&parse_linear("sin⁡x"), false);
    assert!(f.contains("<mi>sin</mi><mo>\u{2061}</mo><mi>x</mi>"), "{f}");
}

// Catches: OMML written without the namespace-qualified attributes and defaults Office reads (a degree-less root
// without degHide shows an empty degree box in PowerPoint; ∑ without its chr becomes an integral).
#[test]
fn catches_omml_office_would_misread() {
    let o = to_omml(&parse_linear("√x+∑▒k"), false, &|upright| {
        if upright {
            "<a:rPr i=\"0\"/>".into()
        } else {
            "<a:rPr i=\"1\"/>".into()
        }
    });
    assert!(
        o.contains(r#"<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e>"#),
        "{o}"
    );
    assert!(o.contains(r#"<m:chr m:val="∑"/><m:limLoc m:val="undOvr"/><m:subHide m:val="1"/><m:supHide m:val="1"/>"#), "{o}");
    assert!(
        o.contains(r#"<m:r><a:rPr i="1"/><m:t>x</m:t></m:r>"#),
        "{o}"
    );
    let f = to_omml(&parse_linear("sin⁡x"), false, &|upright| {
        format!("<p up=\"{upright}\"/>")
    });
    assert!(f.contains(r#"<m:fName><m:r><m:rPr><m:sty m:val="p"/></m:rPr><p up="true"/><m:t>sin</m:t></m:r></m:fName>"#), "{f}");
}

// Catches: the typesetter placing a fraction off the math axis (num and den not above and below the bar, the bar not
// centred), a superscript not raised or a subscript not lowered, a displayed ∑ not taller than inline text, a tall
// bracket not reaching past what it holds, and deep or hostile input panicking or giving a box of no size.
#[test]
fn catches_typeset_boxes_wrong() {
    let size = 20.0;
    let plain = typeset(&parse_linear("x"), false, size);
    let frac = typeset(&parse_linear("a/b"), true, size);
    assert!(
        frac.ascent > plain.ascent && frac.descent > plain.descent,
        "{frac:?}"
    );
    let bar = frac
        .items
        .iter()
        .find_map(|i| match i {
            MathItem::Rule { y, h, .. } => Some(y + h / 2.0),
            _ => None,
        })
        .expect("a fraction bar");
    assert!((bar + size * 0.25).abs() < 0.01, "bar on the axis: {bar}");
    let ys: Vec<f64> = frac
        .items
        .iter()
        .filter_map(|i| match i {
            MathItem::Glyphs { y, text, .. } if text == "a" || text == "b" => Some(*y),
            _ => None,
        })
        .collect();
    assert!(ys[0] < bar && ys[1] > bar, "{ys:?}");

    let sup = typeset(&parse_linear("x^2"), false, size);
    let sub = typeset(&parse_linear("x_i"), false, size);
    let y_of = |l: &MathLayout, t: &str| {
        l.items.iter().find_map(|i| match i {
            MathItem::Glyphs { y, text, size, .. } if text == t => Some((*y, *size)),
            _ => None,
        })
    };
    let (y2, s2) = y_of(&sup, "2").expect("2");
    assert!(
        y2 < -size * 0.3 && s2 < size,
        "raised and smaller: {y2} {s2}"
    );
    let (yi, _) = y_of(&sub, "i").expect("i");
    assert!(yi > size * 0.1, "lowered: {yi}");

    let sum = typeset(&parse_linear("∑_(k=1)^n▒k"), true, size);
    assert!(
        sum.ascent > size * 1.2 && sum.descent > size * 0.8,
        "{sum:?}"
    );

    let tall = typeset(&parse_linear("(a/b)"), true, size);
    assert!(tall.ascent >= frac.ascent && tall.descent >= frac.descent);
    assert!(
        tall.items
            .iter()
            .any(|i| matches!(i, MathItem::Path { .. })),
        "drawn brackets"
    );

    let deep = "x^".repeat(300) + "y";
    let wide = "((".repeat(300);
    for typed in [deep.as_str(), wide.as_str(), "", "■(", "√(", "/", "∑▒"] {
        let l = typeset(&parse_linear(typed), true, size);
        assert!(
            l.width.is_finite() && l.ascent.is_finite() && l.descent.is_finite(),
            "{typed}"
        );
        let svg = to_svg(&l, "#123456");
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
    }
    let svg = to_svg(
        &typeset(&parse_linear("a<b&c"), false, size),
        "red\"><script>",
    );
    assert!(
        !svg.contains("<script>") && svg.contains("&lt;") && svg.contains("&amp;"),
        "{svg}"
    );
}

/// Writes sample equations as SVG under `$NITRO_MATH_SVG_DIR`, to look at.
#[test]
#[ignore]
fn dump_typeset_samples() {
    let Ok(dir) = std::env::var("NITRO_MATH_SVG_DIR") else {
        return;
    };
    let samples = [
        "x=(-b±√(b^2-4ac))/2a",
        "e^(iπ)+1=0",
        "∑_(k=1)^n▒k=(n(n+1))/2",
        "∫_0^1▒f(x)dx",
        "(x+a)^n=∑_(k=0)^n▒(n¦k) x^k a^(n-k)",
        "A=[■(a&b@c&d)]",
        "lim┬(n→∞)⁡(1+1/n)^n=e",
        "√(3&x)+x̂+x̅",
        "f(x)={■(1&x>0@0&\"otherwise\")┤",
        "sin⁡α±sin⁡β=2 sin⁡〖1/2(α±β)〗 cos⁡〖1/2(α∓β)〗",
    ];
    for (i, s) in samples.iter().enumerate() {
        let l = typeset(&parse_linear(s), true, 32.0);
        std::fs::write(format!("{dir}/eq{i}.svg"), to_svg(&l, "#000")).expect("write");
    }
}

// Catches: cases (`{■(…)┤`, a brace with nothing on the right) read with `┤` as a character and a brace added on the
// right, written back without the marker, or saved with a closing brace Office would draw.
#[test]
fn catches_one_sided_brackets_read_wrong() {
    let e = parse_linear("f(x)={■(1&x>0@0&x≤0)┤");
    let Some(Node::Delim { open, close, items }) = e.last() else {
        panic!("{e:?}");
    };
    assert_eq!((open.as_str(), close.as_str()), ("{", ""));
    assert!(
        matches!(items[0].as_slice(), [Node::Matrix { .. }]),
        "{items:?}"
    );
    assert_eq!(to_linear(&e), "f(x)={■(1&x>0@0&x≤0)┤");
    let o = to_omml(&e, false, &plain);
    assert!(o.contains(r#"<m:endChr m:val=""/>"#), "{o}");
    let back = through_omml(&e, false);
    assert_eq!(to_linear(&back.expr), "f(x)={■(1&x>0@0&x≤0)┤");
    assert_eq!(to_linear(&parse_linear("├a/b)")), "├a/b)");
}
