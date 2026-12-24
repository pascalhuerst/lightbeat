//! The path table of the HTTP server, as a pure function so that it can be
//! tested and so that a later feature adds one variant and one line here, and
//! one arm in `server::dispatch`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Who we are; open to everyone on the network.
    Info,
    /// The setup as a save would write it; needs the PIN.
    Setup,
    /// The project as a save would write it; needs the PIN.
    Project,
    /// The web Desk's page; open, it holds nothing private.
    Page,
    /// `POST`: a PIN in, a session token out.
    Login,
    /// `GET`, then upgraded to a WebSocket; needs a token from `Login`.
    Ws,
    /// `GET`, then upgraded to a WebSocket a guest streams layers into; needs
    /// a token from `Login`.
    Layer,
    /// The path exists but not for this method.
    MethodNotAllowed,
    NotFound,
}

/// The path without its query string or fragment.
fn path_of(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or("")
}

/// The value of `key` in the query string, as sent (tokens are hex, so
/// nothing needs decoding).
pub fn query_param<'a>(url: &'a str, key: &str) -> Option<&'a str> {
    let query = url.split('#').next()?.split_once('?')?.1;
    query.split('&').find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
}

pub fn route(method: &str, url: &str) -> Route {
    let path = path_of(url).trim_end_matches('/');
    let (wanted, verb) = match path {
        "" => (Route::Page, "GET"),
        "/api/info" => (Route::Info, "GET"),
        "/api/setup" => (Route::Setup, "GET"),
        "/api/project" => (Route::Project, "GET"),
        "/api/login" => (Route::Login, "POST"),
        "/ws" => (Route::Ws, "GET"),
        "/layer" => (Route::Layer, "GET"),
        _ => return Route::NotFound,
    };
    if method.eq_ignore_ascii_case(verb) { wanted } else { Route::MethodNotAllowed }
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
    fn the_web_desk_has_a_page_a_login_and_a_socket() {
        assert_eq!(route("GET", "/"), Route::Page);
        assert_eq!(route("GET", "/?x=1"), Route::Page);
        assert_eq!(route("POST", "/api/login"), Route::Login);
        assert_eq!(route("GET", "/ws?token=abc"), Route::Ws);
        assert_eq!(route("POST", "/ws"), Route::MethodNotAllowed);
    }

    #[test]
    fn layers_come_in_on_their_own_socket() {
        assert_eq!(route("GET", "/layer?token=abc"), Route::Layer);
        assert_eq!(route("POST", "/layer"), Route::MethodNotAllowed);
    }

    #[test]
    fn a_query_parameter_is_found_by_name() {
        assert_eq!(query_param("/ws?token=abc123", "token"), Some("abc123"));
        assert_eq!(query_param("/ws?x=1&token=abc&y=2", "token"), Some("abc"));
        assert_eq!(query_param("/ws?tokens=abc", "token"), None);
        assert_eq!(query_param("/ws", "token"), None);
    }

    #[test]
    fn query_and_trailing_slash_do_not_matter() {
        assert_eq!(route("GET", "/api/info?x=1"), Route::Info);
        assert_eq!(route("GET", "/api/setup/"), Route::Setup);
    }

    #[test]
    fn other_methods_and_paths_are_refused() {
        assert_eq!(route("POST", "/api/setup"), Route::MethodNotAllowed);
        assert_eq!(route("GET", "/nothing"), Route::NotFound);
        assert_eq!(route("GET", "/api/login"), Route::MethodNotAllowed);
        assert_eq!(route("GET", "/api/infos"), Route::NotFound);
    }
}
