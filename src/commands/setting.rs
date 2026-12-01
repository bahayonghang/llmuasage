//! Profile settings are available before database or logging initialization.
use std::{
    io::{self, IsTerminal, Write},
    path::Path,
};

use anyhow::{Context, Result};
use clap::Subcommand;
use crossterm::{
    cursor::MoveTo,
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};

use super::{cli_errors::Diagnostic, lang};
use crate::common::i18n::{Language, current};

#[derive(Debug, Subcommand)]
pub enum SettingCommand {
    /// Save the CLI and TUI language for this profile.
    Language { language: String },
}

pub fn run(root: &Path, command: Option<&SettingCommand>) -> Result<()> {
    if let Some(SettingCommand::Language { language }) = command {
        return lang::run(root, Some(language));
    }
    let language = current();
    let mut out = io::stdout().lock();
    if !(io::stdin().is_terminal() && out.is_terminal() && io::stderr().is_terminal()) {
        writeln!(
            out,
            "{} {}",
            language.select("Current CLI language:", "当前 CLI 语言："),
            language.code()
        )?;
        writeln!(out, "llmusage setting language zh")?;
        writeln!(out, "llmusage setting language en")?;
        return Ok(());
    }
    let selected = choose(language, &mut out).context(Diagnostic::new(
        "Could not open or operate the language selector",
        "无法打开或操作语言选择器",
    ))?;
    drop(out);
    if let Some(choice) = selected {
        lang::save(root, choice)?;
    }
    Ok(())
}

fn choose(language: Language, out: &mut impl Write) -> io::Result<Option<Language>> {
    // Capture the modes before crossterm can enable raw input or VT output.
    let _modes = modes::Guard::capture()?;
    terminal::enable_raw_mode()?;
    let mut screen = SelectorScreen(out);
    execute!(screen.0, EnterAlternateScreen)?;
    let mut focus = language;
    screen.draw(language, focus)?;
    loop {
        let key = match event::read() {
            Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => key,
            Ok(Event::Resize(..)) => {
                screen.draw(language, focus)?;
                continue;
            }
            Ok(_) => continue,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(error) => return Err(error),
        };
        match key.code {
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right => {
                focus = match focus {
                    Language::Chinese => Language::English,
                    Language::English => Language::Chinese,
                };
                screen.draw(language, focus)?;
            }
            KeyCode::Enter => return Ok(Some(focus)),
            KeyCode::Esc | KeyCode::Char('q' | 'Q') => return Ok(None),
            KeyCode::Char('c' | 'd' | 'z') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Ok(None);
            }
            _ => {}
        }
    }
}

struct SelectorScreen<'a, W: Write>(&'a mut W);

impl<W: Write> SelectorScreen<'_, W> {
    fn draw(&mut self, language: Language, focus: Language) -> io::Result<()> {
        execute!(self.0, MoveTo(0, 0), Clear(ClearType::All))?;
        write!(self.0, "{}\r\n\r\n", language.select("Settings", "设置"))?;
        write!(
            self.0,
            "{}\r\n",
            language.select("Interface language", "界面语言")
        )?;
        write!(
            self.0,
            "{} {}\r\n\r\n",
            language.select("Current:", "当前："),
            language.code()
        )?;
        for (choice, name) in [
            (Language::Chinese, "简体中文"),
            (Language::English, "English"),
        ] {
            let marker = if choice == focus { ">" } else { " " };
            write!(self.0, "{marker} {name}\r\n")?;
        }
        write!(
            self.0,
            "\r\n{}\r\n{}",
            language.select("↑/↓ Move", "↑/↓ 移动"),
            language.select("Enter Save   Esc/q Cancel", "Enter 保存   Esc/q 取消")
        )?;
        self.0.flush()
    }
}

impl<W: Write> Drop for SelectorScreen<'_, W> {
    fn drop(&mut self) {
        let _ = execute!(self.0, LeaveAlternateScreen);
    }
}

#[cfg(not(windows))]
mod modes {
    use crossterm::terminal;
    use std::io;
    pub(super) struct Guard(bool);

    impl Guard {
        pub(super) fn capture() -> io::Result<Self> {
            terminal::is_raw_mode_enabled().map(Self)
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            if !self.0 {
                let _ = terminal::disable_raw_mode();
            }
        }
    }
}

#[cfg(windows)]
mod modes {
    use std::io;
    use std::os::windows::io::{AsRawHandle, RawHandle};
    use windows_sys::Win32::System::Console::{GetConsoleMode, SetConsoleMode};

    // Crossterm's Windows disable_raw_mode sets default input flags. A caller
    // can have a different initial mode, and VT commands may change stdout.
    pub(super) struct Guard([(RawHandle, u32); 2]);

    impl Guard {
        pub(super) fn capture() -> io::Result<Self> {
            let mut modes = [
                (io::stdin().as_raw_handle(), 0),
                (io::stdout().as_raw_handle(), 0),
            ];
            for (handle, mode) in &mut modes {
                // SAFETY: both borrowed standard handles are live throughout the selector.
                if unsafe { GetConsoleMode(*handle, mode) } == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(Self(modes))
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            for (handle, mode) in self.0 {
                // SAFETY: restore the captured mode to its original standard handle.
                unsafe { SetConsoleMode(handle, mode) };
            }
        }
    }
}
