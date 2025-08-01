// src/lib.rs

use turbo::*;
use turbo::keyboard;
use turbo::time::tick;

#[turbo::serialize]
enum Scene {
    MainMenu,
    Lobby { id: String },
    Game { id: String },
    Disconnected { player: String },
}

impl std::fmt::Display for Scene {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Scene::MainMenu => write!(f, "MainMenu"),
            Scene::Lobby { .. } => write!(f, "Lobby"),
            Scene::Game { .. } => write!(f, "Game"),
            Scene::Disconnected { .. } => write!(f, "Disconnected"),
        }
    }
}

#[turbo::serialize]
pub struct Drawing {
    pub prompt: String,
    pub pixels: std::collections::BTreeMap<(i32, i32), u32>,
}

#[turbo::serialize]
pub struct ToolSettings {
    pub size: u32,
    pub color_index: usize,
}
impl ToolSettings {
    pub fn new() -> Self {
        Self { size: 8, color_index: 0 }
    }
}

#[turbo::serialize]
enum Tool { Brush }

#[derive(PartialEq)]
#[turbo::serialize]
enum Screen { Title, Canvas, End }

#[turbo::game]
pub struct GameState {
    scene: Scene,
    user: String,
    online_now: usize,
    in_lobby: Vec<String>,
    tool: Tool,
    settings: ToolSettings,
    palette: [u32;16],
    drawings: Vec<Drawing>,
    current_drawing: usize,
    current_player: usize,
    current_round: usize,
    num_players: usize,
    start_tick: usize,
    countdown_seconds: i32,
    frame: u32,
    screen: Screen,
    canvas_bounds: bounds::Bounds,
}

impl GameState {
    pub fn new() -> Self {
        let num_players = 2;
        let current_player = 0;
        let (sw, sh) = canvas::resolution();
        let size = 96;
        let canvas_bounds = bounds::Bounds::new(
            (sw/2 - size/2) as i32,
            (sh/2 - size/2) as i32,
            size, size
        );
        let drawings = (0..num_players)
            .map(|i| Drawing { prompt: format!("Prompt #{}", i+1), pixels: Default::default() })
            .collect();

        let palette = [
            0xE63946FF, 0xF1A208FF, 0xF78C6BFF, 0x6D597AFF,
            0x355070FF, 0x4CC9F0FF, 0x00A896FF, 0x43AA8BFF,
            0x90BE6DFF, 0xFF6B6BFF, 0xFFB627FF, 0xC77DFFFF,
            0x3A86FFFF, 0x8338ECFF, 0xFB5607FF, 0xFF006EFF,
        ];

        Self {
            scene: Scene::MainMenu,
            user: "NO_ID".to_string(),
            online_now: 0,
            in_lobby: vec![],
            tool: Tool::Brush,
            settings: ToolSettings::new(),
            palette,
            drawings,
            current_drawing: current_player,
            current_player,
            current_round: 0,
            num_players,
            start_tick: tick(),
            countdown_seconds: 10,
            frame: 0,
            screen: Screen::Title,
            canvas_bounds,
        }
    }

    pub fn update(&mut self) {
        let kb = keyboard::get();

        if self.user == "NO_ID" {
            self.user = os::client::user_id().unwrap_or_else(|| "NO_ID".to_string());
        } else if let Some(mm_conn) = matchmaking::MatchmakingChannel::subscribe("GLOBAL") {
            match &mut self.scene {
                Scene::MainMenu => {
                    if kb.enter().just_pressed() {
                        let _ = mm_conn.send(&ClientMsg::FindGame);
                    }
                    while let Ok(msg) = mm_conn.recv() {
                        match msg {
                            ServerMsg::ConnectedUsers { users } => self.online_now = users.len(),
                            ServerMsg::JoinChannel { id } => self.scene = Scene::Lobby { id },
                            _ => {}
                        }
                    }
                }

                Scene::Lobby { id } => {
                    let lobby_id = id.clone();
                    while let Ok(_) = mm_conn.recv() {}
                    if let Some(conn) = matchmaking::GameChannel::subscribe(id) {
                        if kb.key_a().just_pressed() {
                            if &self.user == id {
                                let _ = mm_conn.send(&ClientMsg::CloseLobby);
                                let _ = conn.send(&ClientMsg::CloseLobby);
                            }
                            self.scene = Scene::Disconnected { player: self.user.clone() };
                        }
                        while let Ok(msg) = conn.recv() {
                            match msg {
                                ServerMsg::ConnectedUsers { users } => self.in_lobby = users,
                                ServerMsg::StartGame => {
                                    let _ = mm_conn.send(&ClientMsg::CloseLobby);
                                    self.scene = Scene::Game { id: lobby_id.clone() };
                                    self.screen = Screen::Canvas;
                                    self.start_tick = tick();
                                    self.current_round = 0;
                                    self.current_drawing = self.current_player;
                                }
                                ServerMsg::PlayerLeave { player } => {
                                    self.scene = Scene::Disconnected { player };
                                }
                                _ => {}
                            }
                        }
                    }
                }

                Scene::Game { id } => {
                    if let Some(conn) = matchmaking::GameChannel::subscribe(id) {
                        while let Ok(msg) = conn.recv() {
                            if let ServerMsg::PlayerLeave { player } = msg {
                                self.scene = Scene::Disconnected { player };
                            }
                        }
                    }

                    if self.screen == Screen::Canvas {
                        self.update_canvas();
                        if self.remaining_time() <= 0 {
                            self.current_round += 1;
                            if self.current_round >= self.num_players {
                                self.screen = Screen::End;
                            } else {
                                self.current_drawing = (self.current_player + self.current_round) % self.num_players;
                                self.start_tick = tick();
                            }
                        }
                    } else if self.screen == Screen::End {
                        if kb.enter().just_pressed() {
                            self.scene = Scene::MainMenu;
                        }
                    }
                }

                Scene::Disconnected { .. } => {
                    if kb.enter().just_pressed() {
                        self.scene = Scene::MainMenu;
                    }
                }
            }
        }

        self.frame = self.frame.wrapping_add(1);
        self.draw();
    }

    fn update_canvas(&mut self) {
        let m = mouse::screen();
        let dr = &mut self.drawings[self.current_drawing];
        if m.left.pressed() {
            let r = self.settings.size as i32 / 2;
            let (cx, cy) = m.xy();
            let c = self.palette[self.settings.color_index % self.palette.len()];
            for dx in -r..=r {
                for dy in -r..=r {
                    if dx*dx + dy*dy <= r*r {
                        let px = cx + dx;
                        let py = cy + dy;
                        if self.canvas_bounds.intersects_xy((px, py)) {
                            dr.pixels.insert((px, py), c);
                        }
                    }
                }
            }
        }
    }

    fn remaining_time(&self) -> i32 {
        let elapsed = ((tick().saturating_sub(self.start_tick)) as f32 / 60.).floor() as i32;
        self.countdown_seconds.saturating_sub(elapsed)
    }

    fn draw(&self) {
        clear(0x222034ff);
        match &self.scene {
            Scene::MainMenu => {
                text!("Press ENTER to match", x = 20, y = 20);
                text!("Online now: {}", self.online_now; x = 20, y = 40);
            }
            Scene::Lobby { id } => {
                text!("Lobby ID: {}", id; x = 20, y = 20);
                for (i, u) in self.in_lobby.iter().enumerate() {
                    text!("{}", u; x = 20, y = 40 + i as i32 * 10);
                }
            }
            Scene::Game { .. } => {
                if self.screen == Screen::Canvas {
                    for (&(x, y), &c) in &self.drawings[self.current_drawing].pixels {
                        rect!(x = x, y = y, w = 1, h = 1, color = c);
                    }
                    let time = format!("Time: {}", self.remaining_time().max(0));
                    let (sw, _) = canvas::resolution();
                    text!(&time, x = sw as i32 - 100, y = 10, font="large", color=0x000000ff);
                } else if self.screen == Screen::End {
                    text!("Round Complete! Press ENTER to return.", x = 20, y = 20);
                }
            }
            Scene::Disconnected { player } => {
                text!("{} disconnected", player; x = 20, y = 20);
            }
        }
        text!("User: {}", self.user; x = 1, y = 1);
        text!("Scene: {}", self.scene; x = 1, y = 9);
    }
}

#[turbo::serialize]
pub enum ClientMsg { FindGame, CloseLobby }

#[turbo::serialize]
pub enum ServerMsg {
    ConnectedUsers { users: Vec<String> },
    JoinChannel { id: String },
    StartGame,
    PlayerLeave { player: String },
}

#[turbo::program]
pub mod matchmaking {
    use super::*;
    use turbo::os::server::channel::ChannelSettings;

    #[turbo::channel(name="matchmaking")]
    pub struct MatchmakingChannel {
        online_now: Vec<String>,
        open_game: Option<String>,
    }
    impl ChannelHandler for MatchmakingChannel {
        type Send = ServerMsg;
        type Recv = ClientMsg;
        fn new() -> Self { Self { online_now: vec![], open_game: None } }
        fn on_open(&mut self, s: &mut ChannelSettings) { s.set_interval(16*60*10); }
        fn on_connect(&mut self, u: &str) {
            if !self.online_now.contains(&u.to_string()) {
                self.online_now.push(u.to_string());
            }
            os::server::channel::broadcast(ServerMsg::ConnectedUsers { users: self.online_now.clone() });
        }
        fn on_disconnect(&mut self, u: &str) {
            self.online_now.retain(|p| p != u);
            os::server::channel::broadcast(ServerMsg::ConnectedUsers { users: self.online_now.clone() });
        }
        fn on_data(&mut self, u: &str, data: ClientMsg) {
            match data {
                ClientMsg::FindGame => {
                    if let Some(openg) = &self.open_game {
                        os::server::channel::send(u, ServerMsg::JoinChannel { id: openg.clone() });
                    } else {
                        self.open_game = Some(u.to_string());
                        os::server::channel::send(u, ServerMsg::JoinChannel { id: u.to_string() });
                    }
                }
                ClientMsg::CloseLobby => { self.open_game = None; }
            }
        }
    }

    #[turbo::channel(name="game")]
    pub struct GameChannel {
        players: Vec<String>,
        max_players: usize,
        game_started: bool,
    }
    impl ChannelHandler for GameChannel {
        type Send = ServerMsg;
        type Recv = ClientMsg;
        fn new() -> Self { Self { players: vec![], max_players: 2, game_started: false } }
        fn on_open(&mut self, s: &mut ChannelSettings) { s.set_interval(16*60*10); }
        fn on_connect(&mut self, u: &str) {
            if !self.players.contains(&u.to_string()) {
                self.players.push(u.to_string());
            }
            os::server::channel::broadcast(ServerMsg::ConnectedUsers { users: self.players.clone() });
            if self.players.len() >= self.max_players {
                self.game_started = true;
                os::server::channel::broadcast(ServerMsg::StartGame);
            }
        }
        fn on_disconnect(&mut self, u: &str) {
            self.players.retain(|p| p != u);
            os::server::channel::broadcast(ServerMsg::ConnectedUsers { users: self.players.clone() });
            if self.game_started {
                os::server::channel::broadcast(ServerMsg::PlayerLeave { player: u.to_string() });
            }
        }
        fn on_data(&mut self, u: &str, data: ClientMsg) {
            if let ClientMsg::CloseLobby = data {
                os::server::channel::broadcast(ServerMsg::PlayerLeave { player: u.to_string() });
            }
        }
    }
}
