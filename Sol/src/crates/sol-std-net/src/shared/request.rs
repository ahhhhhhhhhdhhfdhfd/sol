use std::{collections::HashMap, net::SocketAddr, time::Duration};

use url::Url;

use hyper::{HeaderMap, Method, Request as HyperRequest, body::Incoming};

use mlua::prelude::*;

use crate::{
    body::{ReadableBody, handle_incoming_body},
    shared::{
        headers::{hash_map_to_table, header_map_to_table},
        lua::{lua_table_to_header_map, lua_value_to_method},
        tcp::timeout_from_seconds,
    },
};

#[derive(Debug, Clone)]
pub struct RequestOptions {
    pub decompress: bool,
    pub max_redirects: Option<usize>,
    pub timeout: Option<Duration>,
}

impl Default for RequestOptions {
    fn default() -> Self {
        Self {
            decompress: true,
            max_redirects: None,
            timeout: None,
        }
    }
}

impl FromLua for RequestOptions {
    fn from_lua(value: LuaValue, _lua: &Lua) -> LuaResult<Self> {
        if let LuaValue::Nil = value {
            // Nil means default options
            Ok(Self::default())
        } else if let LuaValue::Table(tab) = value {
            // Table means custom options
            let decompress = match tab.get::<Option<bool>>("decompress") {
                Ok(decomp) => Ok(decomp.unwrap_or(true)),
                Err(_) => Err(LuaError::RuntimeError(
                    "Invalid option value for 'decompress' in request options".to_string(),
                )),
            }?;

            // `redirects = false` disables redirects, a number sets the
            // maximum amount of redirects to follow, `true` (or nil) keeps
            // the default limit
            let max_redirects = match tab.get::<LuaValue>("redirects") {
                Ok(LuaValue::Nil) | Ok(LuaValue::Boolean(true)) => None,
                Ok(LuaValue::Boolean(false)) => Some(0),
                Ok(LuaValue::Integer(n)) if n >= 0 => {
                    Some(usize::try_from(n).unwrap_or(usize::MAX))
                }
                Ok(LuaValue::Number(n)) if n.is_finite() && n >= 0.0 => Some(n as usize),
                Ok(other) => {
                    return Err(LuaError::RuntimeError(format!(
                        "Invalid option value for 'redirects' in request options - \
                        expected a boolean or a non-negative number, got {}",
                        other.type_name()
                    )));
                }
                Err(_) => {
                    return Err(LuaError::RuntimeError(
                        "Invalid option value for 'redirects' in request options".to_string(),
                    ));
                }
            };

            let timeout = match tab.get::<Option<f64>>("timeout") {
                Ok(seconds) => timeout_from_seconds(seconds)?,
                Err(_) => {
                    return Err(LuaError::RuntimeError(
                        "Invalid option value for 'timeout' in request options - \
                        expected a number of seconds"
                            .to_string(),
                    ));
                }
            };

            Ok(Self {
                decompress,
                max_redirects,
                timeout,
            })
        } else {
            // Anything else is invalid
            Err(LuaError::FromLuaConversionError {
                from: value.type_name(),
                to: "RequestOptions".to_string(),
                message: Some(format!(
                    "Invalid request options - expected table or nil, got {}",
                    value.type_name()
                )),
            })
        }
    }
}

#[cfg(test)]
mod options_tests {
    use super::*;

    fn parse_options(source: &str) -> LuaResult<RequestOptions> {
        let lua = Lua::new();
        lua.load(source).eval()
    }

    #[test]
    fn defaults_are_decompress_on_and_no_overrides() {
        let options = parse_options("return nil").unwrap();
        assert!(options.decompress);
        assert_eq!(options.max_redirects, None);
        assert_eq!(options.timeout, None);
    }

    #[test]
    fn redirects_false_disables_and_numbers_limit() {
        assert_eq!(
            parse_options("return { redirects = false }")
                .unwrap()
                .max_redirects,
            Some(0)
        );
        assert_eq!(
            parse_options("return { redirects = 3 }")
                .unwrap()
                .max_redirects,
            Some(3)
        );
        assert_eq!(
            parse_options("return { redirects = true }")
                .unwrap()
                .max_redirects,
            None
        );
    }

    #[test]
    fn timeout_is_converted_to_a_duration() {
        assert_eq!(
            parse_options("return { timeout = 1.5 }").unwrap().timeout,
            Some(Duration::from_secs_f64(1.5))
        );
        assert!(parse_options("return { timeout = -1 }").is_err());
    }

    #[test]
    fn invalid_redirects_value_is_rejected() {
        assert!(parse_options("return { redirects = 'yes' }").is_err());
        assert!(parse_options("return { redirects = -1 }").is_err());
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub(crate) inner: HyperRequest<ReadableBody>,
    pub(crate) address: Option<SocketAddr>,
    pub(crate) redirects: Option<usize>,
    pub(crate) max_redirects: Option<usize>,
    pub(crate) timeout: Option<Duration>,
    pub(crate) decompress: bool,
}

impl Request {
    /**
        Creates a new request from a raw incoming request.
    */
    pub async fn from_incoming(
        incoming: HyperRequest<Incoming>,
        decompress: bool,
    ) -> LuaResult<Self> {
        let (parts, body) = incoming.into_parts();

        let (body, decompress) = handle_incoming_body(&parts.headers, body, decompress).await?;

        Ok(Self {
            inner: HyperRequest::from_parts(parts, ReadableBody::from(body)),
            address: None,
            redirects: None,
            max_redirects: None,
            timeout: None,
            decompress,
        })
    }

    /**
        Attaches a socket address to the request.

        This will make the `ip` and `port` fields available on the request.
    */
    pub fn with_address(mut self, address: SocketAddr) -> Self {
        self.address = Some(address);
        self
    }

    /**
        Returns the method of the request.
    */
    pub fn method(&self) -> Method {
        self.inner.method().clone()
    }

    /**
        Returns the path of the request.
    */
    pub fn path(&self) -> &str {
        self.inner.uri().path()
    }

    /**
        Returns the query parameters of the request.
    */
    pub fn query(&self) -> HashMap<String, Vec<String>> {
        let uri = self.inner.uri();

        let mut result = HashMap::<String, Vec<String>>::new();

        if let Some(query) = uri.query() {
            for (key, value) in form_urlencoded::parse(query.as_bytes()) {
                result
                    .entry(key.to_string())
                    .or_default()
                    .push(value.to_string());
            }
        }

        result
    }

    /**
        Returns the headers of the request.
    */
    pub fn headers(&self) -> &HeaderMap {
        self.inner.headers()
    }

    /**
        Returns the body of the request.
    */
    pub fn body(&self) -> &[u8] {
        self.inner.body().as_slice()
    }

    /**
        Clones the inner `hyper` request.
    */
    #[allow(dead_code)]
    pub fn clone_inner(&self) -> HyperRequest<ReadableBody> {
        self.inner.clone()
    }

    /**
        Takes the inner `hyper` request by ownership.
    */
    #[allow(dead_code)]
    pub fn into_inner(self) -> HyperRequest<ReadableBody> {
        self.inner
    }
}

impl<B: Into<ReadableBody>> From<HyperRequest<B>> for Request {
    fn from(inner: HyperRequest<B>) -> Self {
        let (parts, body) = inner.into_parts();
        Self {
            inner: HyperRequest::from_parts(parts, body.into()),
            address: None,
            redirects: None,
            max_redirects: None,
            timeout: None,
            decompress: false,
        }
    }
}

impl FromLua for Request {
    fn from_lua(value: LuaValue, lua: &Lua) -> LuaResult<Self> {
        if let LuaValue::String(s) = value {
            // If we just got a string we assume
            // its a GET request to a given url
            let uri = s.to_str()?;
            let uri = uri.parse().into_lua_err()?;

            let mut request = HyperRequest::new(ReadableBody::empty());
            *request.uri_mut() = uri;

            Ok(Self {
                inner: request,
                address: None,
                redirects: None,
                max_redirects: None,
                timeout: None,
                decompress: RequestOptions::default().decompress,
            })
        } else if let LuaValue::Table(tab) = value {
            // If we got a table we are able to configure the
            // entire request, maybe with extra options too
            let options = match tab.get::<LuaValue>("options") {
                Ok(opts) => RequestOptions::from_lua(opts, lua)?,
                Err(_) => RequestOptions::default(),
            };

            // Extract url (required) + optional structured query params
            let url = tab.get::<LuaString>("url")?;
            let mut url = url.to_str()?.parse::<Url>().into_lua_err()?;
            if let Some(t) = tab.get::<Option<LuaTable>>("query")? {
                let mut query = url.query_pairs_mut();
                for pair in t.pairs::<LuaString, LuaValue>() {
                    let (key, value) = pair?;
                    let key = key.to_str()?;
                    match value {
                        LuaValue::String(value) => {
                            query.append_pair(&key, &value.to_str()?);
                        }
                        LuaValue::Table(values) => {
                            for value in values.sequence_values::<LuaString>() {
                                query.append_pair(&key, &value?.to_str()?);
                            }
                        }
                        other => {
                            return Err(LuaError::FromLuaConversionError {
                                from: other.type_name(),
                                to: "QueryMap".to_string(),
                                message: Some(String::from(
                                    "query values must be a string or an array of strings",
                                )),
                            });
                        }
                    }
                }
            }

            // Extract method
            let method = tab.get::<LuaValue>("method")?;
            let method = lua_value_to_method(&method)?;

            // Extract headers
            let headers = tab.get::<Option<LuaTable>>("headers")?;
            let headers = headers
                .map(|t| lua_table_to_header_map(&t))
                .transpose()?
                .unwrap_or_default();

            // Extract body
            let body = tab.get::<ReadableBody>("body")?;

            // Build the full request
            let mut request = HyperRequest::new(body);
            // append (not extend): extend inserts per name and would keep
            // only one value for repeated header names. HeaderMap's iterator
            // yields the name only on the first value of a name and `None`
            // for its repetitions, so carry the last name forward.
            let mut last_name = None;
            for (name, value) in headers {
                if name.is_some() {
                    last_name = name;
                }
                if let Some(name) = last_name.clone() {
                    request.headers_mut().append(name, value);
                }
            }
            *request.uri_mut() = url.to_string().parse().unwrap();
            *request.method_mut() = method;

            // All good, validated and we got what we need
            Ok(Self {
                inner: request,
                address: None,
                redirects: None,
                max_redirects: options.max_redirects,
                timeout: options.timeout,
                decompress: options.decompress,
            })
        } else {
            // Anything else is invalid
            Err(LuaError::FromLuaConversionError {
                from: value.type_name(),
                to: "Request".to_string(),
                message: Some(format!(
                    "Invalid request - expected string or table, got {}",
                    value.type_name()
                )),
            })
        }
    }
}

impl LuaUserData for Request {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("ip", |_, this| {
            Ok(this.address.map(|address| address.ip().to_string()))
        });
        fields.add_field_method_get("port", |_, this| {
            Ok(this.address.map(|address| address.port()))
        });
        fields.add_field_method_get("method", |_, this| Ok(this.method().to_string()));
        fields.add_field_method_get("path", |_, this| Ok(this.path().to_string()));
        fields.add_field_method_get("query", |lua, this| {
            hash_map_to_table(lua, this.query(), false)
        });
        fields.add_field_method_get("headers", |lua, this| {
            header_map_to_table(lua, this.headers(), this.decompress)
        });
        fields.add_field_method_get("body", |lua, this| lua.create_string(this.body()));
    }
}
