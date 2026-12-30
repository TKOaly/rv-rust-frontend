use std::sync::mpsc::RecvTimeoutError;

use crossterm::{
    cursor,
    event::{Event, KeyCode},
    execute, queue,
    style::{Print, PrintStyledContent, Stylize},
    terminal,
};

use crate::{
    input::InputEvent,
    utils::{self, TimeoutResult},
    TerminalIO, INPUT_TIMEOUT_LONG,
};

pub enum Flow {
    InputLine,
    Clear,
    Exit,
    Timeout,
}

type Action<C> = fn(&mut TerminalIO, &C) -> Flow;
type BarcodeAction<C> = fn(&str, &mut TerminalIO, &C) -> Flow;

struct MenuItem<C> {
    key: String,
    description: String,
    action: Option<Action<C>>,
}

pub struct Menu<'a, C> {
    terminal_io: &'a mut TerminalIO,
    context: &'a C,
    title: String,
    items: Vec<MenuItem<C>>,
    input_line: fn(&C) -> String,
    barcode_action: Option<(String, BarcodeAction<C>)>,
}

impl<'a, C> Menu<'a, C> {
    pub fn new(terminal_io: &'a mut TerminalIO, context: &'a C, title: impl Into<String>) -> Self {
        Self {
            terminal_io,
            context,
            title: title.into(),
            items: Vec::new(),
            input_line: |_| "> ".to_string(),
            barcode_action: None,
        }
    }

    pub fn add_menu_action(
        self,
        key: impl Into<String>,
        description: impl Into<String>,
        action: Action<C>,
    ) -> Self {
        self.push(key, description, Some(action))
    }

    pub fn add_barcode_action(
        mut self,
        description: impl Into<String>,
        action: BarcodeAction<C>,
    ) -> Self {
        self.barcode_action = Some((description.into(), action));
        self
    }

    fn push(
        mut self,
        key: impl Into<String>,
        description: impl Into<String>,
        action: Option<Action<C>>,
    ) -> Self {
        self.items.push(MenuItem {
            key: key.into(),
            description: description.into(),
            action,
        });
        self
    }

    fn print(&mut self, logo: bool) {
        if logo {
            utils::clear_terminal(self.terminal_io);
            utils::print_rv_logo(self.terminal_io);
        }

        let bottom = terminal::size().unwrap().1;
        let writer = &mut self.terminal_io.writer;

        queue!(
            writer,
            cursor::MoveTo(0, bottom),
            Print(format!("=== {} ===\r\n", &self.title))
        )
        .unwrap();

        if let Some((description, _)) = &self.barcode_action {
            queue!(
                writer,
                PrintStyledContent("<barcode>".dark_green().bold()),
                Print(format!(" - {description}\r\n"))
            )
            .unwrap();
        }

        for item in &self.items {
            queue!(
                writer,
                PrintStyledContent(item.key.as_str().dark_green().bold()),
                Print(format!(" - {}\r\n", item.description))
            )
            .unwrap();
        }

        queue!(
            writer,
            PrintStyledContent("<enter>".dark_green().bold()),
            Print(format!(" - exit {}\r\n", self.title)),
        )
        .unwrap();

        utils::printline(self.terminal_io, "");

        let prompt = (self.input_line)(self.context);
        execute!(self.terminal_io.writer, Print(prompt)).unwrap();
    }

    fn submit(&mut self, code: &str) -> Flow {
        match self.barcode_action {
            Some((_, action)) if !code.is_empty() && code.bytes().all(|b| b.is_ascii_digit()) => {
                action(code, self.terminal_io, self.context)
            }
            _ => {
                utils::print_error_line(self.terminal_io, &format!("unknown command: {code}\r\n"));
                Flow::InputLine
            }
        }
    }

    fn read(&mut self) -> Flow {
        let mut command = String::new();

        loop {
            match self.terminal_io.recv.recv_timeout(INPUT_TIMEOUT_LONG) {
                Err(RecvTimeoutError::Timeout) => return Flow::Timeout,

                Ok(InputEvent::Terminal(Event::Key(event))) => match event.code {
                    KeyCode::Char('q') => return Flow::Exit,

                    KeyCode::Char(c) if c.is_ascii_digit() && self.barcode_action.is_some() => {
                        execute!(self.terminal_io.writer, Print(c)).unwrap();
                        command.push(c);
                    }

                    KeyCode::Char(c) => {
                        let action = self
                            .items
                            .iter()
                            .find(|item| item.key.eq_ignore_ascii_case(&c.to_string()))
                            .and_then(|item| item.action);

                        if let Some(action) = action {
                            utils::printline(self.terminal_io, "\n");
                            return action(self.terminal_io, self.context);
                        }
                    }

                    KeyCode::Backspace if command.pop().is_some() => {
                        execute!(
                            self.terminal_io.writer,
                            cursor::MoveLeft(1),
                            Print(" "),
                            cursor::MoveLeft(1)
                        )
                        .unwrap();
                    }

                    KeyCode::Enter => {
                        utils::printline(self.terminal_io, "\r\n");

                        if command.is_empty() {
                            return Flow::Exit;
                        }

                        return self.submit(&command);
                    }

                    KeyCode::Esc => return Flow::Exit,
                    KeyCode::F(5) => return Flow::InputLine,
                    _ => {}
                },

                Ok(InputEvent::Barcode(code)) if self.barcode_action.is_some() => {
                    return self.submit(code.trim())
                }
                Ok(InputEvent::Rfid(_)) => return Flow::Exit,
                _ => {}
            }
        }
    }

    pub fn run(mut self) -> TimeoutResult<()> {
        let mut logo = true;

        loop {
            self.print(logo);
            logo = false;

            match self.read() {
                Flow::InputLine => utils::printline(self.terminal_io, ""),
                Flow::Clear => logo = true,
                Flow::Exit => {
                    return {
                        utils::clear_terminal(self.terminal_io);
                        TimeoutResult::RESULT(())
                    }
                }
                Flow::Timeout => return TimeoutResult::TIMEOUT,
            }
        }
    }
}
