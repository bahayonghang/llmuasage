use super::Preferences;
use crate::{prefs::REFRESH_INTERVALS_MS, workbench::icon::Icon};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Category {
    General,
    Appearance,
}

impl Category {
    pub const ALL: [Self; 2] = [Self::General, Self::Appearance];

    pub fn label(self, p: Preferences) -> &'static str {
        match self {
            Self::General => p.tr("常规", "General"),
            Self::Appearance => p.tr("外观", "Appearance"),
        }
    }

    pub fn identity(self) -> (&'static str, Icon) {
        match self {
            Self::General => ("general", Icon::Settings),
            Self::Appearance => ("appearance", Icon::Theme),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Row {
    Language,
    Refresh,
    Theme,
    Material,
}

impl Row {
    pub const ALL: [Self; 4] = [Self::Language, Self::Refresh, Self::Theme, Self::Material];

    pub fn category(self) -> Category {
        match self {
            Self::Language | Self::Refresh => Category::General,
            Self::Theme | Self::Material => Category::Appearance,
        }
    }

    pub fn position(self) -> usize {
        Self::ALL
            .into_iter()
            .filter(|r| r.category() == self.category())
            .position(|r| r == self)
            .unwrap()
    }

    pub fn order(self) -> isize {
        20 + (self as isize) * 10
    }

    pub fn identity(self) -> (&'static str, Icon) {
        match self {
            Self::Language => ("language", Icon::Language),
            Self::Refresh => ("statistics-refresh", Icon::Refresh),
            Self::Theme => ("theme", Icon::Theme),
            Self::Material => ("backdrop", Icon::Material),
        }
    }

    pub fn shortcut(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Language => Some(("Ctrl+L", "Control+L")),
            Self::Theme => Some(("Ctrl+T", "Control+T")),
            _ => None,
        }
    }

    pub fn title(self, p: Preferences) -> &'static str {
        match self {
            Self::Language => p.tr("界面语言", "Language"),
            Self::Refresh => p.tr("统计刷新", "Statistics refresh"),
            Self::Theme => p.tr("主题", "Theme"),
            Self::Material => p.tr("窗口材质", "Window material"),
        }
    }

    pub fn description(self, p: Preferences) -> &'static str {
        match self {
            Self::Language => p.tr(
                "切换桌面应用的显示语言。",
                "Choose the language for the desktop app.",
            ),
            Self::Refresh => p.tr(
                "定时重读本地报表，不执行同步。",
                "Reread local reports without running sync.",
            ),
            Self::Theme => p.tr(
                "跟随 Windows，或指定浅色或深色。",
                "Match Windows or choose light or dark.",
            ),
            Self::Material => p.tr(
                "设置标题栏、侧栏和页头的背景。",
                "Set the background of the title bar, sidebar and header.",
            ),
        }
    }

    pub fn choices(self, p: Preferences) -> Vec<&'static str> {
        match self {
            Self::Language => vec!["简体中文", "English"],
            Self::Refresh => vec![
                p.tr("关", "Off"),
                p.tr("30 秒", "30 s"),
                p.tr("60 秒", "60 s"),
            ],
            Self::Theme => vec![
                p.tr("跟随系统", "System"),
                p.tr("浅色", "Light"),
                p.tr("深色", "Dark"),
            ],
            Self::Material => vec![p.tr("自动 Mica", "Auto Mica"), p.tr("实色", "Solid")],
        }
    }

    pub fn selection(self, p: Preferences, interval: u64) -> usize {
        match self {
            Self::Language => usize::from(p.english),
            Self::Refresh => REFRESH_INTERVALS_MS
                .iter()
                .position(|&ms| ms == interval)
                .expect("validated refresh interval"),
            Self::Theme if p.follow_system => 0,
            Self::Theme => {
                if p.light {
                    1
                } else {
                    2
                }
            }
            Self::Material => usize::from(p.solid),
        }
    }

    pub fn matches(self, query: &str) -> bool {
        let aliases = match self {
            Self::Language => "locale chinese english 简体中文 语言 ctrl+l",
            Self::Refresh => "auto_refresh_ms timer auto-refresh 30s 60s 自动刷新 间隔 计时",
            Self::Theme => "follow_system_theme light dark system mode 明亮 夜间 配色 ctrl+t",
            Self::Material => "backdrop mica glass transparency 透明 玻璃 云母",
        };
        let needle = query.trim().to_lowercase();
        aliases.contains(&needle)
            || [false, true].into_iter().any(|english| {
                let p = Preferences {
                    english,
                    ..Default::default()
                };
                [self.category().label(p), self.title(p), self.description(p)]
                    .into_iter()
                    .chain(self.choices(p))
                    .any(|label| label.to_lowercase().contains(&needle))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Preferences, REFRESH_INTERVALS_MS, Row};

    #[test]
    fn every_saved_refresh_interval_selects_the_matching_choice_in_each_language() {
        for (english, labels) in [
            (false, ["关", "30 秒", "60 秒"]),
            (true, ["Off", "30 s", "60 s"]),
        ] {
            let p = Preferences {
                english,
                ..Preferences::default()
            };
            let choices = Row::Refresh.choices(p);
            assert_eq!(choices.len(), REFRESH_INTERVALS_MS.len());
            for (ms, label) in [0, 30_000, 60_000].into_iter().zip(labels) {
                let index = Row::Refresh.selection(p, ms);
                assert_eq!(choices[index], label);
                assert_eq!(REFRESH_INTERVALS_MS[index], ms);
            }
        }
    }

    #[test]
    fn finds_hidden_choices_across_languages_categories_and_aliases() {
        for (query, expected) in [
            (" 深色 ", Row::Theme),
            ("WINDOWS", Row::Theme),
            ("标题栏", Row::Material),
            ("backdrop", Row::Material),
            ("中文", Row::Language),
            ("Ctrl+L", Row::Language),
            ("60 s", Row::Refresh),
            ("自动刷新", Row::Refresh),
        ] {
            let hits: Vec<_> = Row::ALL.into_iter().filter(|r| r.matches(query)).collect();
            assert_eq!(hits, [expected], "{query}");
        }
        assert!(!Row::ALL.into_iter().any(|r| r.matches("no-such-option")));
    }
}
