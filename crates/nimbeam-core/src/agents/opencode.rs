use crate::*;

pub(crate) fn opencode_profile() -> Profile {
    Profile {
        label: "OpenCode Go",
        program: "opencode",
        edit_modes: &["build"],
        read_modes: &["plan"],
        sign_in: &["auth", "login"],
        sign_in_word: "",
        signed_in: &[],
        sign_out: &[],
        account_var: "",
        token_vars: &[],
        arguments: |_| vec!["acp".into()],
        opening: acp_opening,
        reply: acp_reply,
        decode: decode_acp,
    }
}
