"""Inyecta la muestra fija sólo en los subprocesos de capturar_frames.py."""
import json
import os
from pathlib import Path

sample_path = os.environ.get("VMAXPANEL_FRAME_SAMPLE")
if sample_path:
    from vmaxpanel import cli
    from vmaxpanel.render.renderer import Renderer

    class FixedRegistry:
        def read(self):
            return json.loads(Path(sample_path).read_text(encoding="utf-8"))

        def close(self):
            pass

    class FixedRenderer(Renderer):
        def __init__(self, layout, *args, **kwargs):
            if layout.background.type == "video":
                from dataclasses import replace
                layout = replace(layout, background=replace(
                    layout.background, type="solid", src=None))
            super().__init__(layout, *args, **kwargs)

    cli.build_registry_without_sensors = lambda: (FixedRegistry(), None)
    cli.Renderer = FixedRenderer
