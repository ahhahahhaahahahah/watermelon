fn main() {
    let protoc = protoc_bin_vendored::protoc_bin_path().expect("vendored protoc is available");
    std::env::set_var("PROTOC", protoc);

    let proto = "../../../protocol/watermelon/ipc/v1/watermelon.proto";
    println!("cargo:rerun-if-changed={proto}");
    prost_build::Config::new()
        .compile_protos(&[proto], &["../../../protocol"])
        .expect("protobuf contract compiles");
}
