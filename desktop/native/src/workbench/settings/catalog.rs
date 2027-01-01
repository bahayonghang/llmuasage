use super::Preferences;
use crate::{
    prefs::{REFRESH_INTERVALS_MS, Schedule},
    workbench::icon::Icon,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Category {
    General,
    Appearance,
    Data,
}

impl Category {
    pub const ALL: [Self; 3] = [Self::General, Self::Appearance, Self::Data];

    /// 每类设置的左右两组。Tab 先走完前一组，再进入后一组。
    pub fn groups(self) -> [&'static [Row]; 2] {
        match self {
            Self::General => [&[Row::Language, Row::Refresh], &[Row::Quota]],
            Self::Appearance => [
                &[Row::Theme, Row::Material],
                &[
                    Row::Family,
                    Row::NumberFont,
                    Row::Size,
                    Row::Scale,
                    Row::Density,
                ],
            ],
            Self::Data => [&[Row::Sources, Row::Ssh], &[Row::Sync, Row::Schedule]],
        }
    }

    pub fn label(self, p: Preferences) -> &'static str {
        match self {
            Self::General => p.tr("常规", "General"),
            Self::Appearance => p.tr("外观与排版", "Appearance & Typography"),
            Self::Data => p.tr("数据与同步", "Data & Sync"),
        }
    }

    pub fn identity(self) -> (&'static str, Icon) {
        match self {
            Self::General => ("general", Icon::Settings),
            Self::Appearance => ("appearance", Icon::Theme),
            Self::Data => ("data", Icon::Sources),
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

    /// 本节重置按钮的 Tab 次序，紧接在本节第一行之前，不越到另一列。
    pub fn reset_order(self) -> isize {
        let first = match self {
            Self::Theme => Row::Theme,
            Self::Material => Row::Material,
            Self::Typography => Row::Family,
        };
        first.order() - 1
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DetailSlot {
    Section(AppearanceSection),
    Row(Row),
    Material(MaterialCard),
    Auxiliary(&'static str),
}

/// “窗口材质”之后的三张卡片，各有一个控件。它们随窗口材质一起被搜到，不占 [`Row`]。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum MaterialCard {
    SurfaceWash,
    ReduceTransparency,
    SolidClearType,
}

impl MaterialCard {
    pub(super) fn control(self) -> &'static str {
        match self {
            Self::SurfaceWash => "surface-wash-slider",
            Self::ReduceTransparency => "reduce-transparency-switch",
            Self::SolidClearType => "solid-cleartype-switch",
        }
    }

    pub(super) fn order(self) -> isize {
        Row::Material.order() + 5 + self as isize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Row {
    Language,
    Refresh,
    Quota,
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
}

/// 由多个控件组成的业务表单，直接显示在卡片里。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Form {
    Sources,
    Ssh,
    Sync,
    Schedule,
    Quota,
}

impl Form {
    /// 合并前单独成类的名称，照旧可以用来搜索。
    fn former_category(self) -> [&'static str; 2] {
        match self {
            Self::Sources => ["数据来源", "Data sources"],
            Self::Ssh => ["SSH", "SSH"],
            Self::Sync => ["同步", "Sync"],
            Self::Schedule => ["定时同步", "Schedule"],
            Self::Quota => ["额度", "Quota"],
        }
    }
}

pub(super) const SIZES: [u8; 9] = [12, 13, 14, 15, 16, 17, 18, 19, 20];
pub(super) const SCALES: [u8; 9] = [80, 90, 100, 110, 120, 125, 130, 140, 150];

impl Row {
    pub const ALL: [Self; 14] = [
        Self::Language,
        Self::Refresh,
        Self::Quota,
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
    ];

    pub fn category(self) -> Category {
        Category::ALL
            .into_iter()
            .find(|category| category.groups().concat().contains(&self))
            .expect("every setting belongs to a category")
    }

    /// 需要整张表单的设置。其余各行只有一个控件，放在标题旁边。
    pub fn form(self) -> Option<Form> {
        match self {
            Self::Sources => Some(Form::Sources),
            Self::Ssh => Some(Form::Ssh),
            Self::Sync => Some(Form::Sync),
            Self::Schedule => Some(Form::Schedule),
            Self::Quota => Some(Form::Quota),
            Self::Language
            | Self::Refresh
            | Self::Theme
            | Self::Material
            | Self::Family
            | Self::NumberFont
            | Self::Size
            | Self::Scale
            | Self::Density => None,
        }
    }

    /// 搜索结果的先后。旧分类名先列出原来的分类，来源名先列来源再列同名的额度服务商。
    pub fn rank(self, query: &str) -> u8 {
        let needle = query.trim().to_lowercase();
        if self.form().is_some_and(|form| {
            form.former_category()
                .iter()
                .any(|name| name.to_lowercase() == needle)
        }) {
            0
        } else if self == Self::Quota && super::sources::matches_source(&needle) {
            2
        } else {
            1
        }
    }

    pub fn order(self) -> isize {
        100 + (self as isize) * 64
    }

    /// 本行标题的 Tab 次序，以及 Tab 是否停在上面。
    pub fn stop(self, searching: bool) -> (isize, bool) {
        if searching {
            // 各结果次序相同，Tab 便按排列先后走。
            (Self::ALL[0].order(), true)
        } else if self.form().is_some() {
            // 表单标题只接收搜索跳转的焦点，排在表单内的控件之前。
            (0, false)
        } else {
            (self.order(), true)
        }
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
            || self.form().is_some_and(|form| {
                form.former_category()
                    .iter()
                    .any(|name| name.to_lowercase().contains(&needle))
            })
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

/// 结果列表和搜索框的 Enter 共用同一顺序。
pub(super) fn search(query: &str, matches: impl Fn(Row) -> bool) -> Vec<Row> {
    let mut hits: Vec<_> = Row::ALL.into_iter().filter(|row| matches(*row)).collect();
    hits.sort_by_key(|row| row.rank(query));
    hits
}

#[cfg(test)]
mod tests {
    use super::{
        AppearanceSection, Category, MaterialCard, Preferences, REFRESH_INTERVALS_MS, Row,
    };

    fn hits(query: &str) -> Vec<Row> {
        super::search(query, |row| row.matches(query))
    }

    #[test]
    fn source_search_finds_registry_rows_and_monitor_only_tools() {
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
            assert_eq!(hits(query), [Row::Schedule], "{query}");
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
    fn three_categories_show_every_setting_once() {
        let name = |category: Category, english| {
            category.label(Preferences {
                english,
                ..Default::default()
            })
        };
        assert_eq!(
            Category::ALL.map(|c| [name(c, false), name(c, true)]),
            [
                ["常规", "General"],
                ["外观与排版", "Appearance & Typography"],
                ["数据与同步", "Data & Sync"],
            ]
        );
        let shown: Vec<_> = Category::ALL
            .into_iter()
            .flat_map(|c| c.groups().concat())
            .collect();
        for row in Row::ALL {
            let count = shown.iter().filter(|other| **other == row).count();
            assert_eq!(count, 1, "{row:?}");
        }
    }

    #[test]
    fn tab_visits_the_left_group_then_the_right_one_with_resets_in_their_section() {
        for category in Category::ALL {
            let groups = category.groups().concat();
            let mut stops: Vec<_> = groups
                .iter()
                .flat_map(|row| {
                    // 一行内的控件依次占用随后的次序，末尾一个不能越到下一行。
                    let last = row.order() + row.choices(Preferences::default()).len() as isize;
                    [(row.order(), row.identity().0), (last, row.identity().0)]
                })
                .collect();
            let mut expected: Vec<_> = groups.iter().map(|row| row.identity().0).collect();
            if category == Category::Appearance {
                stops.extend([
                    (
                        AppearanceSection::Material.reset_order(),
                        "appearance-reset",
                    ),
                    (
                        AppearanceSection::Typography.reset_order(),
                        "typography-reset",
                    ),
                ]);
                stops.extend(
                    [
                        MaterialCard::SurfaceWash,
                        MaterialCard::ReduceTransparency,
                        MaterialCard::SolidClearType,
                    ]
                    .map(|card| (card.order(), card.control())),
                );
                expected = vec![
                    "theme",
                    "appearance-reset",
                    "backdrop",
                    "surface-wash-slider",
                    "reduce-transparency-switch",
                    "solid-cleartype-switch",
                    "typography-reset",
                    "font-family",
                    "number-font",
                    "text-size",
                    "ui-scale",
                    "density",
                ];
            }
            assert!(
                stops
                    .iter()
                    .all(|(order, _)| *order > super::super::RECOVER_ORDER)
            );
            stops.sort();
            let mut visited: Vec<_> = stops.into_iter().map(|(_, name)| name).collect();
            visited.dedup();
            assert_eq!(visited, expected);
        }
    }

    #[test]
    fn former_reading_aliases_list_the_typography_settings() {
        let typography = [
            Row::Family,
            Row::NumberFont,
            Row::Size,
            Row::Scale,
            Row::Density,
        ];
        assert_eq!(hits("阅读"), typography);
        // Quota's description mentions "saved readings", so verify all five
        // former Reading rows match English "Reading" without matching Theme/Material.
        for query in ["Reading", "reading"] {
            let hits = hits(query);
            for row in typography {
                assert!(hits.contains(&row), "{query} missing {row:?}");
            }
            assert!(!hits.contains(&Row::Theme) && !hits.contains(&Row::Material));
        }
    }

    #[test]
    fn former_category_names_in_both_languages_open_the_matching_form_first() {
        for (names, row) in [
            (["数据来源", "Data sources"], Row::Sources),
            (["SSH", "ssh"], Row::Ssh),
            (["同步", "Sync"], Row::Sync),
            (["定时同步", "Schedule"], Row::Schedule),
            (["额度", "Quota"], Row::Quota),
        ] {
            for name in names {
                assert_eq!(hits(name).first(), Some(&row), "{name}");
            }
        }
        for category in Category::ALL {
            for english in [false, true] {
                let p = Preferences {
                    english,
                    ..Default::default()
                };
                let hits = hits(category.label(p));
                for row in category.groups().concat() {
                    assert!(hits.contains(&row), "{row:?} in {category:?}");
                }
            }
        }
    }

    #[test]
    fn source_names_list_sources_before_the_provider_of_the_same_name() {
        for name in ["Claude", "codex", "grok"] {
            let hits = hits(name);
            assert!(hits.contains(&Row::Quota), "{name}");
            assert_eq!(hits.first(), Some(&Row::Sources), "{name}");
        }
        assert_eq!(hits("OpenCode"), [Row::Sources]);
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
            assert_eq!(hits(query), [expected], "{query}");
        }
        assert_eq!(hits("字体"), [Row::Family, Row::NumberFont]);
        assert!(hits("no-such-option").is_empty());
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
            assert_eq!(hits(query), [Row::Theme], "{query}");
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
            assert_eq!(hits(query), [Row::Material], "{query}");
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
