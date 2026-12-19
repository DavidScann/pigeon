//! Meta web session: cookies, bootstrap request and page, GraphQL form fields.
//!
//! Everything here builds or parses data. Nothing sends a request.

pub mod cat;
pub mod cookies;
pub mod graphql;
pub mod icdc;
mod json;
pub mod page;
pub mod request;
pub mod response;

pub use cat::{
    CatRefreshError, MAW_CAT_QUERY_DOC_ID, MAW_CAT_QUERY_NAME, parse_cat_refresh_response,
    prepare_cat_refresh_request,
};
pub use cookies::{CookieError, CookieSlot, RequiredCookie, WebSessionCookies};
pub use graphql::{
    FormFields, GraphqlOperation, GraphqlRequest, common_form_fields, prepare_graphql_request,
};
pub use icdc::{
    ICDC_FETCH_URL, ICDC_REGISTER_URL, IcdcCookies, IcdcFetchResponse, IcdcRegisterResponse,
    IcdcRegistration, IcdcRequest, IcdcRequestError, IcdcResponseError, parse_icdc_fetch_response,
    parse_icdc_register_response, prepare_icdc_fetch_request, prepare_icdc_register_request,
};
pub use page::{
    BootstrapError, BootstrapField, BootstrapPage, CAT_REFRESH_WINDOW_SECS, CryptoAuthToken,
    MessengerWebInit, parse_bootstrap_page,
};
pub use request::{BootstrapRequest, RequestBuildError, WebHost, prepare_bootstrap_request};
pub use response::{
    BootstrapOutcome, BootstrapResponseMeta, CheckpointKind, LoggedOutReason, UnexpectedResponse,
    classify_bootstrap_response,
};
