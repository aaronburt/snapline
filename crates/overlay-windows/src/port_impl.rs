use snapline_core::overlay::RegionShape;
use snapline_core::ports as core_ports;

use crate::{
    MagnifierSettings, MagnifierZoom, OverlayAction, OverlayError, OverlayHostImpl, SelectRequest,
    Theme,
};

impl core_ports::OverlayHost for OverlayHostImpl {
    fn select_region(
        &self,
        request: core_ports::OverlayRequest,
    ) -> Result<core_ports::OverlayResult, core_ports::OverlayError> {
        let result = OverlayHostImpl::select_region(self, to_select(request, Default::default()))
            .map_err(map_error)?;
        Ok(core_ports::OverlayResult {
            action: result.action.map(|action| match action {
                OverlayAction::Copy => core_ports::OverlayAction::Copy,
                OverlayAction::Save | OverlayAction::SaveCopy => core_ports::OverlayAction::Save,
                OverlayAction::Pin => core_ports::OverlayAction::Pin,
                OverlayAction::Upload => core_ports::OverlayAction::Upload,
                OverlayAction::Record => core_ports::OverlayAction::Record,
                OverlayAction::Gif => core_ports::OverlayAction::Gif,
            }),
            selection: result.selection,
            monitor: result.monitor,
            tool: result.tool,
            colour: result.colour,
            image: result.image,
            project: result.project,
        })
    }

    fn select_shape(
        &self,
        request: core_ports::OverlayRequest,
        shape: RegionShape,
    ) -> Result<core_ports::ShapedSelection, core_ports::OverlayError> {
        let result =
            OverlayHostImpl::select_region(self, to_select(request, shape)).map_err(map_error)?;
        Ok(core_ports::ShapedSelection {
            selection: result.selection,
            monitor: result.monitor,
            outline: result.outline,
        })
    }
}

fn to_select(request: core_ports::OverlayRequest, shape: RegionShape) -> SelectRequest {
    SelectRequest {
        shape,
        desktop: request.desktop,
        annotate: request.annotate,
        upload_on_finish: request.upload_on_finish,
        snap: request.snap,
        magnifier: MagnifierSettings {
            enabled: request.magnifier.enabled,
            zoom: match request.magnifier.zoom {
                core_ports::MagnifierZoom::X2 => MagnifierZoom::X2,
                core_ports::MagnifierZoom::X4 => MagnifierZoom::X4,
                core_ports::MagnifierZoom::X8 => MagnifierZoom::X8,
            },
        },
        full_screen_crosshair: request.full_screen_crosshair,
        theme: match request.theme {
            core_ports::OverlayTheme::Dark => Theme::Dark,
            core_ports::OverlayTheme::Light => Theme::Light,
        },
    }
}

fn map_error(error: OverlayError) -> core_ports::OverlayError {
    match error {
        OverlayError::Cancelled => core_ports::OverlayError::Cancelled,
        OverlayError::NoMonitors => core_ports::OverlayError::NoMonitors,
        OverlayError::Thread => {
            core_ports::OverlayError::Failed("The overlay thread could not be started.".to_string())
        }
        OverlayError::Device(message) => core_ports::OverlayError::Failed(message),
    }
}
