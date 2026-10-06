//! Compiles the C03 receivables module byte-for-byte into a throwaway
//! test crate via `#[path]`-include — the standard self-verification lane
//! for unwired module trees (the public `finance::receivables` wiring
//! lands via `proposals/C03/registration.md` and the controller's edits
//! to `finance/mod.rs`). `crate::` paths inside the included module
//! resolve through the shims below to the real `core_lib` modules, so a
//! compile or clippy failure in any receivables file fails here.

mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod render {
    pub use core_lib::render::*;
}
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod posting {
        pub use core_lib::finance::posting::*;
    }
    pub mod settlements {
        pub use core_lib::finance::settlements::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod commercial {
        pub mod master_data {
            pub use core_lib::finance::commercial::master_data::*;
        }
        pub mod documents {
            pub use core_lib::finance::commercial::documents::*;
        }
    }
}

#[allow(dead_code)]
#[path = "../src/finance/receivables/mod.rs"]
pub mod receivables;

#[test]
fn receivables_module_compiles_under_shim() {
    assert!(receivables::TENANT_DDL.contains("ar_open_items"));
}
