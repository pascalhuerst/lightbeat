//! The path table of the HTTP server, as a pure function so that it can be
//! tested and so that a later feature (a web Desk, the WebSocket) adds one
//! variant and one line here, and one arm in `server::dispatch`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Who we are; open to everyone on the network.
    Info,
    /// The setup as a save would write it; needs the PIN.
    Setup,
    /// The project as a save would write it; needs the PIN.
    Project,
    /// The path exists but not for this method.
    MethodNotAllowed,
    NotFound,
}

/// The path without its query string or fragment.
fn path_of(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or("")
}

pub fn route(method: &str, url: &str) -> Route {
    let path = path_of(url).trim_end_matches('/');
    let wanted = match path {
        "/api/info" => Route::Info,
        "/api/setup" => Route::Setup,
        "/api/project" => Route::Project,
        _ => return Route::NotFound,
    };
    if method.eq_ignore_ascii_case("GET") { wanted } else { Route::MethodNotAllowed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_api_paths_are_found() {
        assert_eq!(route("GET", "/api/info"), Route::Info);
        assert_eq!(route("GET", "/api/setup"), Route::Setup);
        assert_eq!(route("GET", "/api/project"), Route::Project);
    }

    #[test]
    fn query_and_trailing_slash_do_not_matter() {
        assert_eq!(route("GET", "/api/info?x=1"), Route::Info);
        assert_eq!(route("GET", "/api/setup/"), Route::Setup);
    }

    #[test]
    fn other_methods_and_paths_are_refused() {
        assert_eq!(route("POST", "/api/setup"), Route::MethodNotAllowed);
        assert_eq!(route("GET", "/"), Route::NotFound);
        assert_eq!(route("GET", "/api/infos"), Route::NotFound);
    }
}
