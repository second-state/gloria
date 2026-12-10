# Network data handling (`net`)

The module `gloria::net` (`crates/gloria/src/net/`) has the data rules of the network side.
The DOM bindings will use it for `location`, `<a href>`, `<form>`, `fetch`, `XMLHttpRequest`,
`document.cookie`, `URL`, and `URLSearchParams`.

Rules of the module:

- It has pure functions and plain types. It does no I/O. The host does the I/O.
- It has no clock. A function that needs the time gets `now` (seconds since 1970-01-01T00:00:00Z).
- It has no random source. The caller gives one.
- It has no public suffix list. The caller gives a predicate.
- It uses only `std`. It has no `unsafe` code.
- It does not depend on other modules of `gloria`.

Each file starts with module documentation: what it implements, the standard and the section,
and the known gaps. The tests are in `crates/gloria/tests/net_*.rs`.

## `net::url` — URL Standard

Types:

- `Url`: the URL record.
- `Host`: `Domain`, `Ipv4`, `Ipv6`, `Opaque`, `Empty`.
- `Path`: `Opaque` or `List`.
- `Origin`: `Opaque` or `Tuple { scheme, host, port }`.
- `ParseError`: `RelativeWithoutBase`, `InvalidScheme`, `HostMissing`, `InvalidHost`, `InvalidPort`, `IdnaNotSupported`.
- `EncodeSet`: the eight percent-encode sets.

Functions:

- `Url::parse(input, base)`, `Url::can_parse(input, base)`, `Url::serialize(exclude_fragment)`.
- Record: `scheme`, `host_record`, `port_number`, `port_or_default`, `path`, `query`, `fragment`,
  `is_special`, `has_opaque_path`, `includes_credentials`, `set_query`, `set_fragment`.
- Getters of the `URL` interface: `href`, `protocol`, `username`, `password`, `host`, `hostname`,
  `port`, `pathname`, `search`, `hash`, `origin`.
- Setters of the `URL` interface: `set_href`, `set_protocol`, `set_username`, `set_password`,
  `set_host`, `set_hostname`, `set_port`, `set_pathname`, `set_search`, `set_hash`.
- `Host::parse(input, is_opaque)`, `Host::serialize`, `Host::is_ip_address`.
- `Origin::serialize`, `Origin::is_opaque`, `Origin::same_origin`, `Origin::schemelessly_same_site`,
  `Origin::same_site`, `registrable_domain(host, is_public_suffix)`.
- `percent_encode`, `percent_decode`, `percent_decode_to_string`, `EncodeSet::contains`.
- `domain_to_ascii`, `domain_to_unicode`, `punycode_encode`, `punycode_decode`.
- `is_special_scheme`, `default_port`, `is_forbidden_host_code_point`, `is_forbidden_domain_code_point`.
- `parse_urlencoded`, `serialize_urlencoded`, `urlencoded_encode` (for `URLSearchParams`).

Main gap: IDNA has no UTS 46 table. `domain_to_ascii` decides ASCII domains and a fixed list of
scripts (Latin-1, Latin Extended-A, Greek, Cyrillic, kana, CJK ideographs, Hangul). For all other
code points the result is `ParseError::IdnaNotSupported`. The result is never a wrong host.

## `net::cookie` — RFC 6265bis

Types:

- `ParsedSetCookie`: the result of the `Set-Cookie` parser.
- `Cookie`: a cookie in the jar.
- `CookieJar`: the cookie store.
- `SameSite`: `None`, `Lax`, `Strict`, `Default`.
- `RequestContext { same_site, top_level_navigation, method }`: the caller computes it.

Functions:

- `parse_set_cookie(header)`, `parse_cookie_date(input)`.
- `domain_match(host, domain)`, `path_match(request_path, cookie_path)`, `default_path(uri_path)`.
- `CookieJar::new`, `CookieJar::with_limits(max_per_domain, max_total)`.
- `CookieJar::set_from_header(header, url, context, now, is_public_suffix)`.
- `CookieJar::cookie_header(url, context, now)`: the value of the `Cookie` header.
- `CookieJar::document_cookie(url, same_site, now)`, `CookieJar::set_document_cookie(value, url, same_site, now, is_public_suffix)`.
- `CookieJar::store(parsed, url, from_http, same_site_allowed, now, is_public_suffix)`.
- `CookieJar::cookies`, `clear`, `remove_expired(now)`, `remove_session_cookies`.
- `CookieJar::serialize(include_session)`, `CookieJar::deserialize(text)`: a line format for the host.
- `Cookie::is_expired(now)`, `Cookie::is_persistent`.

## `net::form` — HTML Standard, form submission

Types:

- `Entry { name, value }`, `EntryValue` (`Text` or `File`), `FormFile { name, content_type, bytes }`.
- `FormMethod` (`Get`, `Post`), `FormEnctype` (`Urlencoded`, `Multipart`, `TextPlain`).
- `FormSubmission { url, method, body }`, `FormBody { content_type, bytes }`.

Functions:

- `Entry::text`, `Entry::file`, `normalize_newlines`, `name_value_pairs`.
- `encode_urlencoded(entries)`, `encode_multipart(entries, boundary)`, `encode_text_plain(entries)`.
- `escape_multipart_name`, `generate_boundary(random)`.
- `FormMethod::from_attribute`, `FormEnctype::from_attribute`.
- `build_submission(action, method, enctype, entries, boundary)`: `GET` replaces the query,
  `POST` makes a body, and `mailto:` gets its special rules.

## `net::mime` — MIME Sniffing Standard, MIME types

- `MimeType::parse`, `MimeType::new`, `MimeType::serialize`.
- `type_`, `subtype`, `essence`, `parameters`, `parameter`, `set_parameter`, `charset`.
- Groups: `is_image`, `is_audio_or_video`, `is_font`, `is_zip_based`, `is_archive`, `is_xml`,
  `is_html`, `is_scriptable`, `is_javascript`, `is_json`.
- `is_javascript_mime_type_essence_match`.
- `is_http_whitespace`, `is_http_token_code_point`, `is_http_token`,
  `is_http_quoted_string_token_code_point`, `collect_http_quoted_string`.

## `net::http` — Fetch Standard and the `Refresh` rules

- Methods: `is_method`, `is_forbidden_method`, `normalize_method`, `is_cors_safelisted_method`.
- Headers: `is_header_name`, `is_header_value`, `normalize_header_value`, `combine_header_values`,
  `split_header_value`.
- Header classes: `is_forbidden_request_header`, `is_forbidden_response_header_name`,
  `is_request_body_header_name`, `is_cors_safelisted_request_header`,
  `is_cors_safelisted_response_header_name`.
- `extract_mime_type(values)` for `Content-Type`.
- `extract_content_length(values)` with the result `ContentLength` (`None`, `Failure`, `Length`).
- `parse_location(value, response_url, request_fragment)` for `Location`.
- `parse_refresh(input)` with the result `Refresh { delay_seconds, url }`, and `Refresh::target`.
  The same function reads the `Refresh` header and `<meta http-equiv=refresh>`.
- `process_data_url(url)` with the result `DataUrl { mime_type, body }`.
- `forgiving_base64_decode`, `base64_encode`, `isomorphic_decode`, `isomorphic_encode`.
- Statuses: `is_null_body_status`, `is_ok_status`, `is_redirect_status`,
  `redirect_changes_method_to_get`.

## `net::encoding` — Encoding Standard and the HTML prescan

- `Encoding`: `Utf8`, `Utf16Be`, `Utf16Le`, `Windows1252`.
- `EncodingLookup`: `Supported(Encoding)` or `NotSupported(name)`.
- `encoding_for_label(label)`: `None` for a label that the standard does not have.
- `sniff_bom`, `decode(bytes, fallback)`, `decode_without_bom_handling(bytes, encoding)`.
- `utf8_decode`, `utf8_decode_without_bom`, `utf8_decode_without_bom_or_fail`.
- `prescan_meta_charset(bytes)`, `extract_charset_from_meta_content(content)`.

Main gap: there is a decoder only for UTF-8, UTF-16LE, UTF-16BE, and windows-1252. The other
encodings (GBK, gb18030, Big5, Shift_JIS, EUC-KR, and the others) need a data table. For them the
lookup gives `NotSupported` with the name of the encoding. The project rules permit `encoding_rs`
for this. The module does not use it. The owner decides this.
