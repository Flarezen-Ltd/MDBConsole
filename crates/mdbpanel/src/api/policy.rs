//! One gate in front of every API route: who is calling, is the account in good standing, and
//! does their role allow this route. The rules themselves live in `perms::policy`.

use crate::auth::{self, CSRF_HEADER, SESSION_COOKIE};
use crate::error::ApiError;
use crate::perms::{self, Policy};
use crate::state::AppState;
use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::CookieJar;

pub async fn enforce(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let method = req.method().clone();
    let matched = req.extensions().get::<MatchedPath>().map(|m| m.as_str().to_string()).unwrap_or_default();
    let path = matched.strip_prefix("/api").unwrap_or(&matched).to_string();
    let pol = perms::policy(&method, &path);
    if pol == Policy::Public {
        return next.run(req).await;
    }

    let jar = CookieJar::from_headers(req.headers());
    let Some(token) = jar.get(SESSION_COOKIE).map(|c| c.value().to_string()) else {
        return ApiError::unauthorized().into_response();
    };
    if !matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") && req.headers().get(CSRF_HEADER).is_none() {
        return ApiError::forbidden("Missing CSRF header").into_response();
    }
    let user = match auth::lookup_session(&st.db, &token).await {
        Ok(Some(u)) => u,
        Ok(None) => return ApiError::unauthorized().into_response(),
        Err(e) => return ApiError::from(e).into_response(),
    };

    if pol != Policy::Gate {
        if user.must_change_password {
            return ApiError::forbidden("Your administrator requires you to choose a new password first.").with_code("password_change_required").into_response();
        }
        if user.email_required {
            return ApiError::forbidden("Add your email address first. It is what you sign in with.").with_code("email_required").into_response();
        }
        if user.two_factor_required {
            return ApiError::forbidden(format!("The {} role requires two-factor authentication. Set it up first.", user.role)).with_code("two_factor_required").into_response();
        }
    }
    if let Policy::Perm(needed) = pol {
        if !perms::has_any(&user.permissions, needed) {
            return ApiError::forbidden(format!("Your role ({}) is not allowed to do this.", user.role)).with_code("forbidden").into_response();
        }
    }
    req.extensions_mut().insert(user);
    next.run(req).await
}
