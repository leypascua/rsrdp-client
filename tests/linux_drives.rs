use ironrdp_rdpdr::{Rdpdr, RdpdrBackend, pdu::efs::*};
use rsrdp_core::config::{MachineProfile, SharedFolderConfig};
use rsrdp_platform::drives::{Drives, folder_id, prepare};
use std::path::Path;
use uuid::Uuid;

const ACCESS_DENIED: u32 = 0xc000_0022;
const GENERIC_READ_WRITE: u32 = 0xc000_0000;

fn header(device_id: u32, major_function: MajorFunction, file_id: u32) -> DeviceIoRequest {
    DeviceIoRequest { device_id, file_id, completion_id: 1, major_function, minor_function: MinorFunction::from(0) }
}

fn open(device_id: u32, create_disposition: CreateDisposition) -> ServerDriveIoRequest {
    ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
        device_io_request: header(device_id, MajorFunction::Create, 0),
        desired_access: DesiredAccess::from_bits_retain(GENERIC_READ_WRITE),
        allocation_size: 0,
        file_attributes: FileAttributes::empty(),
        shared_access: SharedAccess::empty(),
        create_disposition,
        create_options: CreateOptions::empty(),
        path: r"\doc.txt".into(),
    })
}

/// Sends a request and returns `(status, first word of the reply's body)`, then that body.
fn submit(backend: &mut dyn RdpdrBackend, request: ServerDriveIoRequest) -> (u32, u32, Vec<u8>) {
    let reply = backend.handle_drive_io_request(request).unwrap()[0].encode_unframed_pdu().unwrap();
    let word = |at: usize| reply.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    (word(12), word(16), reply)
}

fn read(backend: &mut dyn RdpdrBackend, device_id: u32, file: u32) -> Vec<u8> {
    let device_io_request = header(device_id, MajorFunction::Read, file);
    let request = DeviceReadRequest { device_io_request, length: 16, offset: 0 };
    let (_, length, reply) = submit(backend, ServerDriveIoRequest::DeviceReadRequest(request));
    reply[20..20 + length as usize].to_vec()
}

fn write(backend: &mut dyn RdpdrBackend, device_id: u32, file: u32) -> u32 {
    let device_io_request = header(device_id, MajorFunction::Write, file);
    let request = DeviceWriteRequest { device_io_request, offset: 0, write_data: b"new".to_vec() };
    submit(backend, ServerDriveIoRequest::DeviceWriteRequest(request)).0
}

fn folder(name: &str, dir: &Path, read_only: bool) -> SharedFolderConfig {
    std::fs::write(dir.join("doc.txt"), name).unwrap();
    let (id, share_name, local_path) = (Uuid::nil(), name.into(), dir.into());
    SharedFolderConfig { id, share_name, local_path, read_only, auto_mount: true }
}

/// A machine sharing only these folders, leaving this computer's home and drives alone.
fn drives(folders: Vec<SharedFolderConfig>) -> Drives {
    let mut m = MachineProfile::new(Uuid::nil(), Uuid::nil(), "localhost".into());
    (m.mount_transfer_bridge, m.share_local_drives) = (false, false);
    m.shared_folders = folders;
    let mut drives = Drives::default();
    prepare(&m, &mut drives).unwrap();
    drives
}

#[test]
fn every_drive_serves_its_own_folder_and_keeps_read_only() {
    let (docs, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let shares = vec![folder("docs", docs.path(), true), folder("work", work.path(), false)];
    let product = drives(shares).factory.unwrap().build_rdpdr_backend().unwrap();
    let (mut backend, _) = product.into_parts();
    for (i, name) in ["docs", "work"].iter().enumerate() {
        let (status, file, _) = submit(&mut *backend, open(folder_id(i), CreateDisposition::FILE_OPEN));
        assert_eq!((status, read(&mut *backend, folder_id(i), file)), (0, name.as_bytes().to_vec()));
        let written = write(&mut *backend, folder_id(i), file);
        assert_eq!(written, if i == 0 { ACCESS_DENIED } else { 0 });
    }
    let overwrite = open(folder_id(0), CreateDisposition::FILE_OVERWRITE);
    assert_eq!(submit(&mut *backend, overwrite).0, ACCESS_DENIED);
    drop(backend);
    assert_eq!(std::fs::read_to_string(docs.path().join("doc.txt")).unwrap(), "docs");
    assert_eq!(std::fs::read_to_string(work.path().join("doc.txt")).unwrap(), "newk");
}

#[test]
fn a_drive_can_be_removed_and_added_again() {
    let dir = tempfile::tempdir().unwrap();
    let product = drives(vec![folder("docs", dir.path(), false)]).factory.unwrap().build_rdpdr_backend().unwrap();
    assert!(product.drive_hotplug());
    let (backend, _) = product.into_parts();
    let mut channel = Rdpdr::new(backend, "test".into()).with_drives(Some(vec![(folder_id(0), "docs".into())]));
    channel.remove_drive(folder_id(0)).unwrap();
    channel.add_dynamic_drive(folder_id(0), "docs".into()).unwrap();
}

#[test]
fn the_home_folder_is_announced() {
    let mut m = MachineProfile::new(Uuid::nil(), Uuid::nil(), "localhost".into());
    m.mount_transfer_bridge = false;
    let mut drives = Drives::default();
    prepare(&m, &mut drives).unwrap();
    let product = drives.factory.unwrap().build_rdpdr_backend().unwrap();
    assert!(product.initial_drives().iter().any(|d| format!("{d:?}").contains("home")));
}
