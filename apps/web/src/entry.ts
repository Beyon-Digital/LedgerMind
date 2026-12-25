//! Which app this address opens. A customer's document link (`/d/{token}`) gets
//! its own small page and never the workspace app: none of that code is fetched
//! and no session is read. Everything else is the workspace app.

if (window.location.pathname.startsWith("/d/")) void import("./public-document/main");
else void import("./main");
