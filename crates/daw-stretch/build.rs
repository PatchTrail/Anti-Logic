fn main() {
    println!("cargo::rerun-if-changed=src/wrapper.cpp");
    println!("cargo::rerun-if-changed=vendor");
    cc::Build::new().cpp(true).std("c++14").opt_level(3).warnings(false).include("vendor").file("src/wrapper.cpp").compile("daw_stretch");
}
