use super::Preferences;
use crate::{
    prefs::{REFRESH_INTERVALS_MS, Schedule},
    workbench::icon::Icon,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Category {
    General,
    Appearance,
    Sources,
    Ssh,
    Sync,
    Schedule,
    Quota,
}

impl Category {
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::Appearance,
        Self::Sources,
        Self::Ssh,
        Self::Sync,
        Self::Schedule,
        Self::Quota,
    ];

    pub fn label(self, p: Preferences) -> &'static str {
        match self {
            Self::General => p.tr("常规", "General"),
            Self::Appearance => p.tr("外观与排版", "Appearance & Typography"),
            Self::Quota => p.tr("额度", "Quota"),
            Self::Sources => p.tr("数据来源", "Data sources"),
            Self::Ssh => "SSH",
            Self::Sync => p.tr("同步", "Sync"),
            Self::Schedule => p.tr("定时同步", "Schedule"),
        }
    }

    pub fn identity(self) -> (&'static str, Icon) {
        match self {
            Self::General => ("general", Icon::Settings),
            Self::Appearance => ("appearance", Icon::Theme),
            Self::Sources => ("sources", Icon::Sources),
            Self::Ssh => ("ssh", Icon::Host),
            Self::Sync => ("sync", Icon::Sync),
            Self::Schedule => ("schedule", Icon::Idle),
            Self::Quota => ("quota-settings", Icon::Quota),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum AppearanceSection {
    Theme,
    Material,
    Typography,
}

impl AppearanceSection {
    #[cfg(test)]
    pub const ALL: [Self; 3] = [Self::Theme, Self::Material, Self::Typography];

    pub fn identity(self) -> &'static str {
        match self {
            Self::Theme => "section-theme",
            Self::Material => "section-material",
            Self::Typography => "section-typography",
        }
    }

    pub fn title(self, p: Preferences) -> &'static str {
        match self {
            Self::Theme => p.tr("主题与配色", "Theme & colors"),
            Self::Material => p.tr("毛玻璃与窗口材质", "Glass & window material"),
            Self::Typography => p.tr("字体与排版", "Typography"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DetailSlot {
    Section(AppearanceSection),
    Row(Row),
    Auxiliary(&'static str),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct VisibleIndexMap {
    slots: Vec<DetailSlot>,
}

impl VisibleIndexMap {
    pub fn clear(&mut self) {
        self.slots.clear();
    }

    pub fn push(&mut self, slot: DetailSlot) -> usize {
        let index = self.slots.len();
        self.slots.push(slot);
        index
    }

    pub fn index_of_row(&self, row: Row) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| *slot == DetailSlot::Row(row))
    }

    #[cfg(test)]
    pub fn index_of_section(&self, section: AppearanceSection) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| *slot == DetailSlot::Section(section))
    }

    #[cfg(test)]
    pub fn index_of_aux(&self, key: &'static str) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| *slot == DetailSlot::Auxiliary(key))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Row {
    Language,
    Refresh,
    Theme,
    Material,
    Family,
    NumberFont,
    Size,
    Scale,
    Density,
    Sources,
    Ssh,
    Sync,
    Schedule,
    Quota,
}

pub(super) const SIZES: [u8; 9] = [12, 13, 14, 15, 16, 17, 18, 19, 20];
pub(super) const SCALES: [u8; 9] = [80, 90, 100, 110, 120, 125, 130, 140, 150];

impl Row {
    pub const ALL: [Self; 14] = [
        Self::Language,
        Self::Refresh,
        Self::Theme,
        Self::Material,
        Self::Family,
        Self::NumberFont,
        Self::Size,
        Self::Scale,
        Self::Density,
        Self::Sources,
        Self::Ssh,
        Self::Sync,
        Self::Schedule,
        Self::Quota,
    ];

    pub fn category(self) -> Category {
        match self {
            Self::Language | Self::Refresh => Category::General,
            Self::Quota => Category::Quota,
            Self::Sources => Category::Sources,
            Self::Ssh => Category::Ssh,
            Self::Sync => Category::Sync,
            Self::Schedule => Category::Schedule,
            Self::Theme
            | Self::Material
            | Self::Family
            | Self::NumberFont
            | Self::Size
            | Self::Scale
            | Self::Density => Category::Appearance,
        }
    }

    #[cfg(test)]
    pub fn section(self) -> Option<AppearanceSection> {
        match self {
            Self::Theme => Some(AppearanceSection::Theme),
            Self::Material => Some(AppearanceSection::Material),
            Self::Family | Self::NumberFont | Self::Size | Self::Scale | Self::Density => {
                Some(AppearanceSection::Typography)
            }
            _ => None,
        }
    }

    /// 点开后在原位展开下级内容的行。其余各行的控件直接放在卡片里。
    pub fn disclosed(self) -> bool {
        matches!(
            self,
            Self::Sources | Self::Ssh | Self::Sync | Self::Schedule | Self::Quota
        )
    }

    pub fn order(self) -> isize {
        100 + (self as isize) * 64
    }

    pub fn identity(self) -> (&'static str, Icon) {
        match self {
            Self::Language => ("language", Icon::Language),
            Self::Refresh => ("statistics-refresh", Icon::Refresh),
            Self::Theme => ("theme", Icon::Theme),
            Self::Material => ("backdrop", Icon::Material),
            Self::Family => ("font-family", Icon::Family),
            Self::NumberFont => ("number-font", Icon::Family),
            Self::Size => ("text-size", Icon::Size),
            Self::Scale => ("ui-scale", Icon::Scale),
            Self::Density => ("density", Icon::Density),
            Self::Sources => ("local-sources", Icon::Sources),
            Self::Ssh => ("remote-hosts", Icon::Host),
            Self::Sync => ("sync-defaults", Icon::Sync),
            Self::Schedule => ("scheduled-sync", Icon::Idle),
            Self::Quota => ("quota-providers", Icon::Quota),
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
            Self::Family => p.tr("字体", "Font family"),
            Self::NumberFont => p.tr("等宽数字字体", "Number font"),
            Self::Size => p.tr("字号", "Text size"),
            Self::Scale => p.tr("应用缩放", "App scale"),
            Self::Density => p.tr("密度", "Density"),
            Self::Quota => p.tr("额度服务商与缓存", "Quota providers and cache"),
            Self::Sources => p.tr("本地同步来源", "Local sync sources"),
            Self::Ssh => p.tr("SSH 主机", "SSH hosts"),
            Self::Sync => p.tr("同步范围与并发", "Sync window and concurrency"),
            Self::Schedule => p.tr("自动同步", "Scheduled sync"),
        }
    }

    pub fn description(self, p: Preferences) -> &'static str {
        match self {
            Self::Quota => p.tr(
                "仅在查看额度时使用已启用服务商的现有登录。停用后不再显示旧读数。",
                "Quota uses existing sign-ins on demand. Turning a provider off hides its saved readings.",
            ),
            Self::Ssh => p.tr(
                "同步仅联系已启用的主机。远端按主机水位续传，不受本地最近天数限制。",
                "Sync contacts enabled hosts only. Each uses its own watermark, independent of local recent days.",
            ),
            Self::Sync => p.tr(
                "仅影响下次普通同步。报表筛选不再限制导入，统计刷新只读。",
                "Applies to the next ordinary sync. Report filters no longer limit imports. Refresh only reads statistics.",
            ),
            Self::Schedule => p.tr(
                "仅在窗口打开时运行。选择间隔后自动保存，首次同步从下一个间隔开始。",
                "Runs only while the window is open. Changes save automatically. The first sync runs after one interval.",
            ),
            Self::Sources => p.tr(
                "更改自动保存，下次同步生效。停用后仍可查询历史。",
                "Changes save automatically for the next sync. Disabled sources keep their history.",
            ),
            Self::Language => p.tr(
                "切换桌面应用的显示语言。",
                "Choose the language for the desktop app.",
            ),
            Self::Refresh => p.tr(
                "定时重读本地报表，不执行同步。",
                "Reread local reports without running sync.",
            ),
            Self::Theme => p.tr(
                "跟随 Windows，或选择浅色、深色或 OLED 纯黑。",
                "Match Windows, or choose light, dark, or OLED Pure Black.",
            ),
            Self::Material => p.tr(
                "设置标题栏、侧栏和页头的背景。",
                "Set the background of the title bar, sidebar and header.",
            ),
            Self::Family => p.tr(
                "搜索并选择本机正文字体。",
                "Search and choose a local body font.",
            ),
            Self::NumberFont => p.tr(
                "用于表格、图表与统计列的等宽数字。",
                "Monospace digits for tables, charts and metrics.",
            ),
            Self::Size => p.tr(
                "调整正文、行距和标题。",
                "Resize text, line spacing and headings.",
            ),
            Self::Scale => p.tr("同时缩放文字与控件。", "Scale text and controls together."),
            Self::Density => p.tr(
                "调整留白与表格行高。",
                "Adjust spacing and table row height.",
            ),
        }
    }

    pub fn choices(self, p: Preferences) -> Vec<String> {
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
                p.tr("OLED 纯黑", "OLED Pure Black"),
            ],
            Self::Material => vec!["Mica", "Mica Alt", "Acrylic", p.tr("实色", "Solid")],
            Self::Size => return SIZES.map(|s| format!("{s} px")).into(),
            Self::Scale => return SCALES.map(|s| format!("{s}%")).into(),
            Self::Density => vec![
                p.tr("紧凑", "Compact"),
                p.tr("标准", "Standard"),
                p.tr("宽松", "Relaxed"),
            ],
            Self::Quota => return super::quota::labels(p),
            Self::Sources => super::sources::action_labels(p),
            Self::Ssh => super::ssh::action_labels(p),
            Self::Sync => super::sync::labels(p),
            Self::Schedule => {
                return Schedule::INTERVALS
                    .map(|minutes| super::schedule::interval(p, minutes))
                    .into();
            }
            Self::Family | Self::NumberFont => vec![],
        }
        .into_iter()
        .map(str::to_owned)
        .collect()
    }

    pub fn summary(
        self,
        p: Preferences,
        interval: u64,
        reading: &crate::prefs::Reading,
        schedule: Schedule,
    ) -> String {
        let index = match self {
            Self::Quota => return p.tr("桌面 · TUI", "Desktop · TUI").into(),
            Self::Sources | Self::Ssh | Self::Sync => {
                return p
                    .tr(
                        "桌面 · CLI · TUI · 本地 Web",
                        "Desktop · CLI · TUI · Local web",
                    )
                    .into();
            }
            Self::Schedule => return super::schedule::interval(p, schedule.minutes),
            Self::Family => return reading.family.clone(),
            Self::NumberFont => {
                return reading
                    .number_font
                    .clone()
                    .unwrap_or_else(|| p.tr("自动", "Auto").to_owned());
            }
            Self::Size => return format!("{} px", reading.text_size),
            Self::Scale => return format!("{}%", reading.ui_scale),
            Self::Density => reading.density as usize,
            Self::Language => usize::from(p.english),
            Self::Refresh => REFRESH_INTERVALS_MS
                .iter()
                .position(|&ms| ms == interval)
                .expect("validated refresh interval"),
            Self::Theme => super::appearance::theme_index(p),
            Self::Material => crate::prefs::Backdrop::ALL
                .iter()
                .position(|&b| b == p.backdrop)
                .unwrap_or(0),
        };
        self.choices(p).swap_remove(index)
    }

    pub fn matches(self, query: &str) -> bool {
        let aliases = match self {
            Self::Language => "locale chinese english 简体中文 语言 ctrl+l",
            Self::Refresh => "auto_refresh_ms timer auto-refresh 30s 60s 自动刷新 间隔 计时",
            Self::Theme => {
                "follow_system_theme light dark system mode oled pure black 纯黑 明亮 夜间 配色 跟随系统 ctrl+t"
            }
            Self::Material => {
                "backdrop mica mica alt mica_alt acrylic 亚克力 云母 glass 毛玻璃 transparency 透明 玻璃 surface_wash 柔雾 雾度 通透度 reduce_transparency 降低透明度 cleartype solid_cleartype 清晰文本 实色 窗口材质"
            }
            Self::Family => {
                "font_family typeface segoe ui 字体 字型 阅读 reading 恢复排版默认 reset typography"
            }
            Self::NumberFont => {
                "number_font tabular monospace mono digits numeric consolas cascadia courier 等宽 数字 字体 字型 阅读 reading 恢复排版默认 reset typography"
            }
            Self::Size => "text_size font size 字号 正文 文字大小 阅读 reading",
            Self::Scale => "ui_scale zoom 界面缩放 放大 缩小 阅读 reading",
            Self::Density => "density spacing 行高 间距 阅读 reading",
            Self::Quota => {
                "quota providers ttl_seconds cache 授权 启用 停用 缓存有效期 已启用 已停用 enabled disabled"
            }
            Self::Ssh => {
                "ssh remote host label target handshake version protocol watermark enable disable remove add register 远端 远程 标识 目标 连接 测试 握手 协议 启用 停用 登记 移除 水位"
            }
            Self::Sync => {
                "sync.recent_days parallelism auto unlimited days threads 自动 不限 并发 线程 天数"
            }
            Self::Schedule => {
                "schedule_minutes schedule_ssh schedule_pricing automatic sync auto sync auto-sync remote hosts pricing timer interval next run last run 远端 主机 价格 联网 授权 间隔 计划 下次运行 最近结果"
            }
            Self::Sources => {
                "local folders paths shared passive file directory sync monitor auto detect 启用 停用 同步 目录 文件 监测 检测 被动 共享 自动发现"
            }
        };
        let needle = query.trim().to_lowercase();
        (self == Self::Sources && super::sources::matches_source(&needle))
            || aliases.contains(&needle)
            || [false, true].into_iter().any(|english| {
                let p = Preferences {
                    english,
                    ..Default::default()
                };
                if self == Self::Schedule
                    && super::schedule::actions(p)
                        .iter()
                        .any(|(_, label, _)| label.to_lowercase().contains(&needle))
                {
                    return true;
                }
                [self.category().label(p), self.title(p), self.description(p)]
                    .into_iter()
                    .any(|label| label.to_lowercase().contains(&needle))
                    || self
                        .choices(p)
                        .iter()
                        .any(|label| label.to_lowercase().contains(&needle))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Preferences, REFRESH_INTERVALS_MS, Row};

    #[test]
    fn source_search_finds_collapsed_registry_rows_and_monitor_only_tools() {
        for name in [
            "codex",
            "Antigravity IDE",
            "Cindy",
            "copilot",
            "Enabled",
            "Disabled",
            "Use default",
            "Add folder",
            "Remove folder",
            "添加目录",
            "移除目录",
            "Check paths",
            "恢复自动",
            "选文件",
            "全部停用",
            "已启用",
            "来源",
            "目录",
            "OpenCode",
        ] {
            assert!(Row::Sources.matches(name), "{name}");
        }
    }

    #[test]
    fn schedule_search_distinguishes_network_permissions_from_statistics_refresh() {
        for query in [
            "schedule_minutes",
            "schedule_ssh",
            "schedule_pricing",
            "Scheduled sync",
            "自动同步",
            "定时同步",
            "15 min",
            "60 分钟",
            "Allow SSH",
            "允许在线更新价格",
            "Reset schedule",
        ] {
            let hits: Vec<_> = Row::ALL
                .into_iter()
                .filter(|row| row.matches(query))
                .map(|row| row.identity().0)
                .collect();
            assert_eq!(hits, ["scheduled-sync"], "{query}");
        }
    }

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
                assert_eq!(
                    Row::Refresh.summary(p, ms, &Default::default(), Default::default()),
                    label
                );
            }
        }
    }

    #[test]
    fn reading_category_is_merged_into_seven_categories_with_three_sections_and_aliases() {
        use super::{AppearanceSection, Category, DetailSlot, VisibleIndexMap};
        assert_eq!(Category::ALL.len(), 7);
        assert_eq!(
            Category::Appearance.label(Preferences::default()),
            "外观与排版"
        );
        assert_eq!(
            Category::Appearance.label(Preferences {
                english: true,
                ..Default::default()
            }),
            "Appearance & Typography"
        );
        assert_eq!(AppearanceSection::ALL.len(), 3);
        for row in [
            Row::Family,
            Row::NumberFont,
            Row::Size,
            Row::Scale,
            Row::Density,
        ] {
            assert_eq!(row.category(), Category::Appearance);
            assert_eq!(row.section(), Some(AppearanceSection::Typography));
        }
        assert_eq!(Row::Theme.section(), Some(AppearanceSection::Theme));
        assert_eq!(Row::Material.section(), Some(AppearanceSection::Material));

        let zh_hits: Vec<_> = Row::ALL.into_iter().filter(|r| r.matches("阅读")).collect();
        assert_eq!(
            zh_hits,
            [
                Row::Family,
                Row::NumberFont,
                Row::Size,
                Row::Scale,
                Row::Density,
            ]
        );
        // Quota's description mentions "saved readings", so verify all five
        // former Reading rows match English "Reading" without matching Theme/Material.
        for query in ["Reading", "reading"] {
            let hits: Vec<_> = Row::ALL.into_iter().filter(|r| r.matches(query)).collect();
            for row in [
                Row::Family,
                Row::NumberFont,
                Row::Size,
                Row::Scale,
                Row::Density,
            ] {
                assert!(hits.contains(&row), "{query} missing {row:?}");
            }
            assert!(!hits.contains(&Row::Theme) && !hits.contains(&Row::Material));
        }

        // Scroll index mapping accounts for section headers and auxiliary cards.
        let mut map = VisibleIndexMap::default();
        map.push(DetailSlot::Section(AppearanceSection::Theme));
        map.push(DetailSlot::Row(Row::Theme));
        map.push(DetailSlot::Section(AppearanceSection::Material));
        map.push(DetailSlot::Row(Row::Material));
        map.push(DetailSlot::Auxiliary("material-diagnostics"));
        map.push(DetailSlot::Section(AppearanceSection::Typography));
        map.push(DetailSlot::Row(Row::Family));
        map.push(DetailSlot::Auxiliary("typography-preview"));
        assert_eq!(map.index_of_section(AppearanceSection::Material), Some(2));
        assert_eq!(map.index_of_row(Row::Material), Some(3));
        assert_eq!(map.index_of_aux("material-diagnostics"), Some(4));
        assert_eq!(map.index_of_row(Row::Family), Some(6));
        assert_eq!(map.index_of_aux("typography-preview"), Some(7));
        assert_eq!(map.index_of_row(Row::Sources), None);
    }

    #[test]
    fn row_order_stride_prevents_focus_collisions_across_settings() {
        for pair in Row::ALL.windows(2) {
            assert!(pair[1].order() - pair[0].order() >= 64);
        }
        assert!(Row::ALL[0].order() > super::super::RECOVER_ORDER);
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
            ("18 px", Row::Size),
            ("19 px", Row::Size),
            ("20 px", Row::Size),
            ("字号", Row::Size),
            ("text_size", Row::Size),
            ("ui_scale", Row::Scale),
            ("150%", Row::Scale),
            ("等宽", Row::NumberFont),
            ("number_font", Row::NumberFont),
            ("tabular", Row::NumberFont),
            ("monospace", Row::NumberFont),
            ("consolas", Row::NumberFont),
            ("compact", Row::Density),
            ("宽松", Row::Density),
            ("自动刷新", Row::Refresh),
            ("额度服务商", Row::Quota),
            ("10 min", Row::Quota),
            ("缓存有效期", Row::Quota),
        ] {
            let hits: Vec<_> = Row::ALL.into_iter().filter(|r| r.matches(query)).collect();
            assert_eq!(hits, [expected], "{query}");
        }
        let font_hits: Vec<_> = Row::ALL.into_iter().filter(|r| r.matches("字体")).collect();
        assert_eq!(font_hits, [Row::Family, Row::NumberFont]);
        assert!(!Row::ALL.into_iter().any(|r| r.matches("no-such-option")));
    }

    #[test]
    fn theme_and_material_aliases_route_hidden_targets_cleanly() {
        for query in [
            "oled",
            "pure black",
            "OLED Pure Black",
            "纯黑",
            "follow_system_theme",
            "跟随系统",
            "明亮",
            "夜间",
            "配色",
            "ctrl+t",
        ] {
            let hits: Vec<_> = Row::ALL.into_iter().filter(|r| r.matches(query)).collect();
            assert_eq!(hits, [Row::Theme], "{query}");
        }
        for query in [
            "backdrop",
            "mica",
            "mica alt",
            "mica_alt",
            "acrylic",
            "亚克力",
            "云母",
            "glass",
            "毛玻璃",
            "transparency",
            "透明",
            "surface_wash",
            "柔雾",
            "雾度",
            "通透度",
            "reduce_transparency",
            "降低透明度",
            "cleartype",
            "solid_cleartype",
            "清晰文本",
            "实色",
            "窗口材质",
        ] {
            let hits: Vec<_> = Row::ALL.into_iter().filter(|r| r.matches(query)).collect();
            assert_eq!(hits, [Row::Material], "{query}");
        }
        for english in [false, true] {
            let base = Preferences {
                english,
                ..Preferences::default()
            };
            assert_eq!(Row::Theme.choices(base).len(), 4);
            assert_eq!(Row::Material.choices(base).len(), 4);
            assert_eq!(
                Row::Theme.summary(
                    Preferences { oled: true, ..base },
                    0,
                    &Default::default(),
                    Default::default(),
                ),
                base.tr("OLED 纯黑", "OLED Pure Black")
            );
            assert_eq!(
                Row::Material.summary(
                    Preferences {
                        backdrop: crate::prefs::Backdrop::Acrylic,
                        ..base
                    },
                    0,
                    &Default::default(),
                    Default::default(),
                ),
                "Acrylic"
            );
        }
    }
}
