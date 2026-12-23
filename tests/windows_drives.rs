use ironrdp_rdpdr::{Rdpdr, RdpdrBackend, pdu::efs::*};
use rsrdp_core::config::{MachineProfile, SharedFolderConfig};
use rsrdp_platform::drives::folder_id;
use uuid::Uuid;

fn header(major_function: MajorFunction, file_id: u32) -> DeviceIoRequest {
    DeviceIoRequest {
        device_id: folder_id(0),
        file_id,
        completion_id: 1,
        major_function,
        minor_function: MinorFunction::from(0),
    }
}

fn open(path: &str, create_disposition: CreateDisposition) -> ServerDriveIoRequest {
    let request = DeviceCreateRequest {
        device_io_request: header(MajorFunction::Create, 0),
        desired_access: DesiredAccess::from_bits_retain(1),
        allocation_size: 0,
        file_attributes: FileAttributes::empty(),
        shared_access: SharedAccess::empty(),
        create_disposition,
        create_options: CreateOptions::empty(),
        path: path.into(),
    };
    ServerDriveIoRequest::ServerCreateDriveRequest(request)
}
fn setup(path: &std::path::Path, out: &mut rsrdp_platform::drives::Drives) {
    let mut m = MachineProfile::new(Uuid::nil(), Uuid::nil(), "localhost".into());
    (m.mount_transfer_bridge, m.share_local_drives) = (false, false);
    m.shared_folders.push(SharedFolderConfig {
        id: Uuid::nil(),
        share_name: "Docs".into(),
        local_path: path.into(),
        read_only: true,
        auto_mount: true,
    });
    rsrdp_platform::drives::prepare(&m, out).unwrap();
}
fn submit(backend: &mut dyn RdpdrBackend, request: ServerDriveIoRequest, response: &mut Vec<u8>) {
    let messages = backend.handle_drive_io_request(request).unwrap();
    *response = messages[0].encode_unframed_pdu().unwrap();
}
fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn read_only_irps() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("doc.txt"), b"data").unwrap();
    let mut factory = Default::default();
    setup(dir.path(), &mut factory);
    let product = factory.factory.unwrap().build_rdpdr_backend().unwrap();
    assert!(product.drive_hotplug());
    let (mut backend, _) = product.into_parts();
    let mut reply = vec![];
    submit(&mut *backend, open(r"\doc.txt", CreateDisposition::FILE_OPEN), &mut reply);
    assert_eq!(word(&reply, 12), 0);
    let handle = word(&reply, 16);
    check_io(&mut *backend, handle);
    drop(backend);
    assert_eq!(std::fs::read(dir.path().join("doc.txt")).unwrap(), b"data");
}

fn check_io(backend: &mut dyn RdpdrBackend, id: u32) {
    let mut reply = vec![];
    let read = DeviceReadRequest { device_io_request: header(MajorFunction::Read, id), length: 4, offset: 0 };
    submit(backend, ServerDriveIoRequest::DeviceReadRequest(read), &mut reply);
    assert!(reply.ends_with(b"data"));
    let write =
        DeviceWriteRequest { device_io_request: header(MajorFunction::Write, id), offset: 0, write_data: vec![0] };
    submit(backend, ServerDriveIoRequest::DeviceWriteRequest(write), &mut reply);
    assert!(matches!(word(&reply, 12), 0xc0000022 | 0xc00000a2));
    for path in [r"\doc.txt", r"\..\outside", r"\CON.txt"] {
        submit(backend, open(path, CreateDisposition::FILE_OVERWRITE), &mut reply);
        assert_ne!(word(&reply, 12), 0);
    }
}

#[test]
fn remount_configured_root() {
    let dir = tempfile::tempdir().unwrap();
    let mut factory = Default::default();
    setup(dir.path(), &mut factory);
    let (backend, _) = factory.factory.unwrap().build_rdpdr_backend().unwrap().into_parts();
    let mut channel = Rdpdr::new(backend, "test".into()).with_drives(Some(vec![(folder_id(0), "Docs".into())]));
    channel.remove_drive(folder_id(0)).unwrap();
    channel.add_dynamic_drive(folder_id(0), "Docs".into()).unwrap();
}
