use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Route {
    Home,
    Session { session_id: String },
    Settings,
    Help,
}

impl Default for Route {
    fn default() -> Self {
        Self::Home
    }
}

impl std::fmt::Display for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Route::Home => write!(f, "Home"),
            Route::Session { session_id } => write!(f, "Session: {}", session_id),
            Route::Settings => write!(f, "Settings"),
            Route::Help => write!(f, "Help"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Router {
    /// Stack of visited routes. The last entry is always the current route.
    history: Vec<Route>,
    current: Route,
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}

impl Router {
    pub fn new() -> Self {
        Self {
            history: vec![Route::Home],
            current: Route::Home,
        }
    }

    pub fn current(&self) -> &Route {
        &self.current
    }

    pub fn navigate(&mut self, route: Route) {
        if self.current != route {
            self.current = route.clone();
            self.history.push(route);
        }
    }

    /// Pop the current route and return to the one visited before it. Because
    /// `history` stores visited routes with the current one on top, this lands
    /// on the actual previous screen (for example the session that opened
    /// Settings) instead of skipping back to Home.
    pub fn go_back(&mut self) -> bool {
        if self.history.len() > 1 {
            self.history.pop();
            if let Some(prev) = self.history.last() {
                self.current = prev.clone();
                return true;
            }
        }
        false
    }

    pub fn is_home(&self) -> bool {
        matches!(self.current, Route::Home)
    }

    pub fn is_session(&self) -> bool {
        matches!(self.current, Route::Session { .. })
    }

    pub fn session_id(&self) -> Option<&str> {
        match &self.current {
            Route::Session { session_id } => Some(session_id),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str) -> Route {
        Route::Session {
            session_id: id.to_string(),
        }
    }

    #[test]
    fn go_back_from_settings_returns_to_previous_session_not_home() {
        let mut router = Router::new();
        router.navigate(session("ses_1"));
        router.navigate(Route::Settings);
        assert_eq!(router.current(), &Route::Settings);

        assert!(router.go_back());
        assert_eq!(router.current(), &session("ses_1"));
    }

    #[test]
    fn go_back_from_settings_opened_on_home_returns_home() {
        let mut router = Router::new();
        router.navigate(Route::Settings);
        assert!(router.go_back());
        assert!(router.is_home());
    }

    #[test]
    fn go_back_walks_the_full_visit_stack() {
        let mut router = Router::new();
        router.navigate(session("ses_1"));
        router.navigate(Route::Help);
        router.navigate(Route::Settings);

        assert!(router.go_back());
        assert_eq!(router.current(), &Route::Help);
        assert!(router.go_back());
        assert_eq!(router.current(), &session("ses_1"));
        assert!(router.go_back());
        assert!(router.is_home());
        assert!(!router.go_back());
    }

    #[test]
    fn navigating_to_the_current_route_does_not_grow_history() {
        let mut router = Router::new();
        router.navigate(session("ses_1"));
        router.navigate(session("ses_1"));
        router.navigate(Route::Settings);
        router.navigate(Route::Settings);

        assert!(router.go_back());
        assert_eq!(router.current(), &session("ses_1"));
        assert!(router.go_back());
        assert!(router.is_home());
    }

    #[test]
    fn default_router_behaves_like_new() {
        let mut router = Router::default();
        router.navigate(session("ses_1"));
        router.navigate(Route::Settings);
        assert!(router.go_back());
        assert_eq!(router.current(), &session("ses_1"));
    }
}
