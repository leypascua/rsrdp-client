//! IronRDP's Linux backend serves one directory, so each redirected drive gets its own.
use super::linux::Shares;
use ironrdp_core::impl_as_any;
use ironrdp_pdu::PduResult;
use ironrdp_rdpdr::{RdpdrBackend, RdpdrBackendFactory, RdpdrBackendFactoryResult, RdpdrBackendProduct, RdpdrDrive};
use ironrdp_rdpdr::{pdu::RdpdrPdu, pdu::efs::*, pdu::esc::*};
use ironrdp_rdpdr_native::backend::NixRdpdrBackend;
use ironrdp_svc::SvcMessage;
use std::collections::HashMap;

pub struct Factory(pub(super) Shares);

impl RdpdrBackendFactory for Factory {
    fn build_rdpdr_backend(&self) -> RdpdrBackendFactoryResult<RdpdrBackendProduct> {
        let table = self.0.lock();
        let announced = table.drives.iter().filter(|(_, share)| share.announce);
        let drives = announced.map(|(&id, share)| RdpdrDrive::new(id, share.name.clone())).collect();
        let router = Router { shares: self.0.clone(), open: HashMap::new() };
        Ok(RdpdrBackendProduct::new(Box::new(router), drives).with_drive_hotplug(true))
    }
}

struct Router {
    shares: Shares,
    open: HashMap<u32, NixRdpdrBackend>,
}

impl std::fmt::Debug for Router {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Router").field("open", &self.open.keys()).finish()
    }
}

impl_as_any!(Router);

impl Router {
    /// The backend serving a drive. An unknown drive gets one without a directory, which fails.
    fn backend(&mut self, device_id: u32) -> &mut NixRdpdrBackend {
        let shares = &self.shares;
        self.open.entry(device_id).or_insert_with(|| {
            let root = shares.lock().drives.get(&device_id).and_then(|s| s.root.to_str().map(str::to_owned));
            NixRdpdrBackend::new(root.unwrap_or_default())
        })
    }

    fn read_only(&self, device_id: u32) -> bool {
        self.shares.lock().drives.get(&device_id).is_some_and(|s| s.read_only)
    }
}

fn device(request: &ServerDriveIoRequest) -> u32 {
    use ServerDriveIoRequest::*;
    match request {
        ServerCreateDriveRequest(r) => r.device_io_request.device_id,
        ServerDriveQueryInformationRequest(r) => r.device_io_request.device_id,
        DeviceCloseRequest(r) => r.device_io_request.device_id,
        ServerDriveQueryDirectoryRequest(r) => r.device_io_request.device_id,
        ServerDriveNotifyChangeDirectoryRequest(r) => r.device_io_request.device_id,
        ServerDriveQueryVolumeInformationRequest(r) => r.device_io_request.device_id,
        DeviceControlRequest(r) => r.header.device_id,
        DeviceReadRequest(r) => r.device_io_request.device_id,
        DeviceWriteRequest(r) => r.device_io_request.device_id,
        DeviceFlushBuffersRequest(r) => r.device_io_request.device_id,
        ServerDriveSetInformationRequest(r) => r.device_io_request.device_id,
        ServerDriveLockControlRequest(r) => r.device_io_request.device_id,
        ServerDriveQuerySecurityRequest(r) => r.device_io_request.device_id,
        ServerDriveSetSecurityRequest(r) => r.device_io_request.device_id,
    }
}

/// The refusal for a request that would change a read-only drive; `None` lets it through.
fn refusal(request: &ServerDriveIoRequest) -> PduResult<Option<RdpdrPdu>> {
    use ServerDriveIoRequest::*;
    let reply = |header: &DeviceIoRequest| DeviceIoResponse::new(header.clone(), NtStatus::ACCESS_DENIED);
    Ok(match request {
        ServerCreateDriveRequest(r) if creates_or_deletes(r) => {
            let (device_io_reply, information) = (reply(&r.device_io_request), Information::empty());
            Some(RdpdrPdu::DeviceCreateResponse(DeviceCreateResponse { device_io_reply, file_id: 0, information }))
        }
        DeviceWriteRequest(r) => {
            let device_io_reply = reply(&r.device_io_request);
            Some(RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse { device_io_reply, length: 0 }))
        }
        ServerDriveSetInformationRequest(r) => {
            let refused = ClientDriveSetInformationResponse::new(r, NtStatus::ACCESS_DENIED);
            Some(RdpdrPdu::ClientDriveSetInformationResponse(refused.map_err(|e| ironrdp_pdu::encode_err!(e))?))
        }
        _ => None,
    })
}

/// Anything but opening what exists can create or truncate a file.
fn creates_or_deletes(request: &DeviceCreateRequest) -> bool {
    request.create_disposition != CreateDisposition::FILE_OPEN
        || request.create_options.contains(CreateOptions::FILE_DELETE_ON_CLOSE)
}

impl RdpdrBackend for Router {
    fn reset(&mut self) -> PduResult<()> {
        self.open.clear();
        Ok(())
    }

    fn add_drive(&mut self, device_id: u32) -> PduResult<()> {
        if !self.shares.lock().drives.contains_key(&device_id) {
            return Err(ironrdp_pdu::pdu_other_err!("unknown drive"));
        }
        Ok(())
    }

    /// Dropping the backend closes its files, so the drive can be ejected.
    fn remove_drive(&mut self, device_id: u32) -> PduResult<Vec<SvcMessage>> {
        self.open.remove(&device_id);
        Ok(Vec::new())
    }

    fn handle_server_device_announce_response(&mut self, _: ServerDeviceAnnounceResponse) -> PduResult<()> {
        Ok(())
    }

    fn handle_scard_call(
        &mut self,
        _: DeviceControlRequest<ScardIoCtlCode>,
        _: ScardCall,
    ) -> PduResult<Vec<SvcMessage>> {
        Ok(Vec::new())
    }

    fn handle_drive_io_request(&mut self, request: ServerDriveIoRequest) -> PduResult<Vec<SvcMessage>> {
        let device_id = device(&request);
        if self.read_only(device_id)
            && let Some(refused) = refusal(&request)?
        {
            return Ok(vec![SvcMessage::from(refused)]);
        }
        self.backend(device_id).handle_drive_io_request(request)
    }

    fn handle_drive_device_control(
        &mut self,
        request: DecodedDeviceControlRequest<AnyIoCtlCode>,
    ) -> PduResult<Vec<SvcMessage>> {
        self.backend(request.request.header.device_id).handle_drive_device_control(request)
    }

    fn poll_deferred_messages(&mut self) -> PduResult<Vec<SvcMessage>> {
        let mut messages = Vec::new();
        for backend in self.open.values_mut() {
            messages.extend(backend.poll_deferred_messages()?);
        }
        Ok(messages)
    }
}
