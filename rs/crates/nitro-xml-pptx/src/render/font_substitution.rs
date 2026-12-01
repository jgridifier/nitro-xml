// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/pptx/core/utils/font-substitution.ts; changes in PROVENANCE.md.

pub use nitro_xml_render::font_substitution::substitute_font_family_stack;
#[cfg(test)]
use nitro_xml_render::font_substitution::DEFAULT_FONT_FAMILY_STACK;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn informal_roman_short_stack() {
        // Catches: script/display faces forced through Calibri/Carlito ahead of sans-serif.
        let stack = substitute_font_family_stack(Some("Informal Roman"));
        assert_eq!(stack, "\"Informal Roman\", \"Informal\", sans-serif");
    }

    // Catches: CJK faces missing from the table (YaHei fell to Liberation Sans), which changed
    // the measured GDI tracking and the painted Latin glyphs vs upstream (bug64693).
    #[test]
    fn microsoft_yahei_uses_cjk_chain_and_lookup_is_exact() {
        assert_eq!(
            substitute_font_family_stack(Some("Microsoft YaHei")),
            "\"Microsoft YaHei\", \"Noto Sans CJK SC\", \"PingFang SC\", sans-serif"
        );
        // Negative control: upstream keys are case-sensitive, so a lowercased name is unmapped.
        assert_eq!(
            substitute_font_family_stack(Some("microsoft yahei")),
            "\"microsoft yahei\", sans-serif"
        );
    }

    #[test]
    fn calibri_metric_clone_chain() {
        let stack = substitute_font_family_stack(Some("Calibri"));
        assert!(stack.starts_with("\"Calibri\""));
        assert!(stack.contains("\"Carlito\""));
        assert!(stack.ends_with("sans-serif"));
    }

    #[test]
    fn missing_font_uses_default_stack() {
        let stack = substitute_font_family_stack(None);
        assert_eq!(stack, DEFAULT_FONT_FAMILY_STACK);
    }
}
