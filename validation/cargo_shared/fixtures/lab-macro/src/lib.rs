use proc_macro::TokenStream;

#[proc_macro]
pub fn lab_value(_input: TokenStream) -> TokenStream {
    "7".parse().unwrap()
}
