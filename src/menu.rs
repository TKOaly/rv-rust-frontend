use std::{sync::mpsc::RecvTimeoutError, time::Duration};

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
    TerminalIO, INPUT_TIMEOUT_LONG, INPUT_TIMEOUT_SHORT,
};

pub enum Flow {
    InputLine,
    Clear,
    Exit,
    Timeout,
}

type Action<C> = Box<dyn Fn(&mut TerminalIO, &C) -> Flow>;
type BarcodeAction<C> = Box<dyn Fn(&str, &mut TerminalIO, &C) -> Flow>;

struct MenuItem<C> {
    key: String,
    description: String,
    action: Option<Action<C>>,
}

pub struct Menu<'a, C> {
    terminal_io: &'a mut TerminalIO,
    context: &'a C,
    title: String,
    exit_label: String,
    items: Vec<MenuItem<C>>,
    input_line: fn(&C) -> String,
    barcode_action: Option<BarcodeAction<C>>,
    timeout: Duration,
    timeout_message: Option<String>,
    header: fn(&mut TerminalIO, &C),
    show_logo: bool,
}

impl<'a, C> Menu<'a, C> {
    pub fn new(terminal_io: &'a mut TerminalIO, context: &'a C, title: impl Into<String>) -> Self {
        let title = title.into();

        Self {
            terminal_io,
            context,
            title: title.clone(),
            exit_label: format!("exit {title}"),
            items: Vec::new(),
            input_line: |_| "> ".to_string(),
            barcode_action: None,
            timeout: INPUT_TIMEOUT_SHORT,
            timeout_message: None,
            header: |_, _| {},
            show_logo: true,
        }
    }

    pub fn add_menu_action(
        self,
        key: impl Into<String>,
        description: impl Into<String>,
        action: impl Fn(&mut TerminalIO, &C) -> Flow + 'static,
    ) -> Self {
        self.push(key, description, Some(Box::new(action)))
    }

    pub fn add_legacy_menu_action<T: 'static>(
        self,
        key: impl Into<String>,
        description: impl Into<String>,
        action: impl Fn(&mut TerminalIO, &C) -> TimeoutResult<T> + 'static,
    ) -> Self {
        self.add_menu_action(key, description, move |io, c| match action(io, c) {
            TimeoutResult::TIMEOUT => Flow::Timeout,
            TimeoutResult::RESULT(_) => Flow::InputLine,
        })
    }

    pub fn add_menu_action_with_long_timeout<T: 'static>(
        self,
        key: impl Into<String>,
        description: impl Into<String>,
        action: fn(Duration, &mut TerminalIO, &C) -> TimeoutResult<T>,
    ) -> Self
    where
        C: 'static,
    {
        self.push(
            key,
            description,
            Some(Box::new(move |io, c| {
                match action(INPUT_TIMEOUT_LONG, io, c) {
                    TimeoutResult::TIMEOUT => Flow::Timeout,
                    TimeoutResult::RESULT(_) => Flow::Clear,
                }
            })),
        )
    }

    pub fn add_menu_action_with_short_timeout<T: 'static>(
        self,
        key: impl Into<String>,
        description: impl Into<String>,
        action: fn(Duration, &mut TerminalIO, &C) -> TimeoutResult<T>,
    ) -> Self
    where
        C: 'static,
    {
        self.push(
            key,
            description,
            Some(Box::new(move |io, c| {
                match action(INPUT_TIMEOUT_SHORT, io, c) {
                    TimeoutResult::TIMEOUT => Flow::Timeout,
                    TimeoutResult::RESULT(_) => Flow::Clear,
                }
            })),
        )
    }

    pub fn add_barcode_action<T: 'static>(
        mut self,
        description: impl Into<String>,
        action: impl Fn(&str, &mut TerminalIO, &C) -> TimeoutResult<T> + 'static,
    ) -> Self {
        self.barcode_action = Some(Box::new(move |code, io, c| match action(code, io, c) {
            TimeoutResult::TIMEOUT => Flow::Timeout,
            TimeoutResult::RESULT(_) => Flow::InputLine,
        }));
        self.push("<barcode>", description, None)
    }

    pub fn add_submenu<T: 'static>(
        self,
        key: impl Into<String>,
        description: impl Into<String>,
        action: impl Fn(&mut TerminalIO, &C) -> TimeoutResult<T> + 'static,
    ) -> Self {
        self.push(
            key,
            description,
            Some(Box::new(move |io, c| match action(io, c) {
                TimeoutResult::TIMEOUT => Flow::Timeout,
                TimeoutResult::RESULT(_) => Flow::Clear,
            })),
        )
    }

    pub fn input_line(mut self, input_line: fn(&C) -> String) -> Self {
        self.input_line = input_line;
        self
    }

    pub fn show_logo(mut self, show: bool) -> Self {
        self.show_logo = show;
        self
    }

    pub fn exit_label(mut self, label: impl Into<String>) -> Self {
        self.exit_label = label.into();
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
    
    pub fn timeout_message(mut self, message: impl Into<String>) -> Self {
        self.timeout_message = Some(message.into());
        self
    }

    pub fn header(mut self, header: fn(&mut TerminalIO, &C)) -> Self {
        self.header = header;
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
            Print(format!(" - {}\r\n", self.exit_label)),
        )
        .unwrap();

        utils::printline(self.terminal_io, "");

        let input_line = (self.input_line)(self.context);
        execute!(self.terminal_io.writer, Print(input_line)).unwrap();
    }

    fn submit(&mut self, code: &str) -> Flow {
        if let Some(action) = &self.barcode_action {
            if !code.is_empty() && code.bytes().all(|b| b.is_ascii_digit()) {
                return action(code, self.terminal_io, self.context);
            }
        }

        utils::print_error_line(self.terminal_io, &format!("unknown command: {code}\r\n"));

        Flow::InputLine
    }

    fn read(&mut self) -> Flow {
        let mut command = String::new();

        loop {
            match self.terminal_io.recv.recv_timeout(self.timeout) {
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(message) = self.timeout_message.as_ref() {
                        utils::printline(self.terminal_io, message);
                        std::thread::sleep(Duration::from_secs(2));
                    }
                    return Flow::Timeout;
                }

                Ok(InputEvent::Terminal(Event::Key(event))) => match event.code {
                    KeyCode::Char('q') => return Flow::Exit,

                    KeyCode::Char(c) if c.is_ascii_digit() && self.barcode_action.is_some() => {
                        execute!(self.terminal_io.writer, Print(c)).unwrap();
                        command.push(c);
                    }

                    KeyCode::Char(c) => {
                        let pressed = c.to_string();

                        if let Some(action) = self
                            .items
                            .iter()
                            .find(|item| item.key.eq_ignore_ascii_case(&pressed))
                            .and_then(|item| item.action.as_ref())
                        {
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
