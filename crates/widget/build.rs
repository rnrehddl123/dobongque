//! 실행 파일에 넣을 것을 준비한다.

/// 실행 파일의 아이콘, 매니페스트, 버전 정보.
fn main() {
    println!("cargo::rerun-if-changed=widget.ico");
    println!("cargo::rerun-if-changed=widget.manifest");
    winresource::WindowsResource::new()
        .set_icon("widget.ico")
        .set_manifest_file("widget.manifest")
        .set_language(0x0412)
        // 작업 관리자, 시작 앱 목록, 트레이 설정에 보이는 이름
        .set("FileDescription", "도봉퀘")
        .set("ProductName", "도봉퀘")
        .compile()
        .unwrap();
}
