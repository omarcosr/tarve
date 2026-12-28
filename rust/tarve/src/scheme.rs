//! The theme the UI renders in (packages/core/src/theme.ts `colorScheme`).
use tarve_style::theme::ColorScheme;

/// The colour scheme the UI renders in now: its window theme's (`theme_color_scheme`). With the
/// `"system"` theme it is the system's setting, and changes with it.
pub fn color_scheme() -> ColorScheme {
    crate::dom::with(|dom| tarve_style::theme::color_scheme(dom.theme))
}

#[cfg(test)]
mod tests {
    use super::color_scheme;
    use crate::prelude::*;
    use crate::testing::Headless;
    use tarve_style::theme::ColorScheme;

    #[test]
    fn it_is_the_rendered_themes() {
        let _light = Headless::new(|| view! { <Text>"light"</Text> }, None);
        assert_eq!(color_scheme(), ColorScheme::Light);
        drop(_light);
        let _dark = Headless::new(
            || view! { <Window theme={darkTheme}><Text>"dark"</Text></Window> },
            None,
        );
        assert_eq!(color_scheme(), ColorScheme::Dark);
    }
}
