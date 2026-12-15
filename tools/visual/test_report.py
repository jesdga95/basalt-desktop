import unittest
from PIL import Image
import report


class ReviewTests(unittest.TestCase):
    def test_changed_evidence_requires_another_review(self):
        entry = {"fingerprint": "one"}
        self.assertEqual(report.review_status(entry), "Pending")
        entry["review"] = {"fingerprint": "one", "decision": "Approved"}
        self.assertEqual(report.review_status(entry), "Approved")
        entry["fingerprint"] = "two"
        self.assertEqual(report.review_status(entry), "Changed since review")

    def test_screens_and_scenes_are_linked(self):
        keys = [entry[0] for entry in report.SCREENS]
        self.assertEqual(len(keys), len(set(keys)))
        for scene in report.SCENES.values():
            self.assertIn(scene, keys)

    def test_designed_controls_keep_their_centers_and_insets(self):
        ref = {"send":[100,20,36,36], "salty-submit":[104,24,28,28], "sidebar":[0,0,220,680], "machine-row":[10,625,200,43],
               "server-menu":[10,300,300,200], "server-local":[15,335,290,36]}
        for name in ("send", "salty-submit"):
            self.assertEqual(report.design_bounds(name, ref), [102,22,32,32])
        self.assertEqual(report.design_bounds("server-menu", ref), [10,300,200,200])
        self.assertEqual(report.design_bounds("server-local", ref), [15,335,190,36])
        self.assertEqual(report.icon_shift([49,345,16,16], ref), 0)
        self.assertEqual(report.icon_shift([287,345,10,11], ref), -100)
        self.assertEqual(report.icon_shift([220,640,18,18], ref), 0)
        self.assertEqual(ref["server-menu"], [10,300,300,200])
        self.assertEqual(report.design_bounds("sidebar", ref), ref["sidebar"])
        switch = {"engine-switch-1":[124,20,86,38]}
        self.assertEqual(report.design_bounds("engine-switch-1", switch), [174,23,36,32])

    def test_server_pages_require_actions_and_readable_card_text(self):
        case = dict(scene="engine-running",path="test",icons=[],lines=[],
                    anchors={key:{"delta":0} for key in report.ANCHORS})
        with self.assertRaisesRegex(ValueError, "missing card descriptions"):
            report.check_server_page(case)
        case["lines"] = [dict(kind="engine detail",delta=0.5,y=123) for _ in range(3)]
        report.check_server_page(case)
        case["lines"][0]["delta"] = 1.5
        with self.assertRaisesRegex(ValueError,"clipped card description"):
            report.check_server_page(case)
        case.update(scene="models-transfer",lines=[])
        case["anchors"]["model-pause-2"]["delta"] = 1.2
        del case["anchors"]["model-cancel-2"]
        with self.assertRaisesRegex(ValueError,"model-cancel-2.*model-pause-2"):
            report.check_server_page(case)

    def test_benchmark_requires_every_button_and_icon(self):
        case = dict(scene="bench-result",path="test",
                    icons=[dict(name="card-"+key,blank=False) for key in ("close","swap","copy","down")],
                    anchors={key:{"delta":0} for key in report.ANCHORS})
        report.check_benchmark(case)
        case["icons"][1]["blank"]=True
        del case["anchors"]["copy-card"]
        with self.assertRaisesRegex(ValueError, "card-swap.*copy-card"):
            report.check_benchmark(case)

    def test_colors_and_dimensions(self):
        a = Image.new("RGB", (2, 1), "red")
        b = a.copy()
        b.putpixel((1, 0), (0, 0, 255))
        self.assertEqual(report.pixel_delta(a, b)[1], 50)
        with self.assertRaises(ValueError):
            report.pixel_delta(a, b.resize((1, 1)))

    def test_sidebar_detects_a_missing_hover_even_below_image_threshold(self):
        ref = Image.new("RGB",(20,20),"#18191c")
        port = Image.new("RGB",(20,20),"#141517")
        self.assertEqual(report.pixel_delta(ref,port)[1],0)
        controls = {"new":[0,0,20,20]}
        case = dict(scene="hover-new",path="test",icons=[],
                    anchors={key:{"delta":0} for key in report.ANCHORS},
                    paint=report.control_paint("hover-new",controls,ref,port,1))
        with self.assertRaisesRegex(ValueError,"new fill"):
            report.check_sidebar(case)
        case["paint"] = report.control_paint("hover-new",controls,ref,ref,1)
        report.check_sidebar(case)
        case["anchors"]["chat-demo"]["delta"] = 1.5
        with self.assertRaisesRegex(ValueError,"chat-demo"):
            report.check_sidebar(case)

    def test_salty_requires_primary_config_action_fill(self):
        case = dict(scene="config-entry",path="test",icons=[],
                    anchors={key:{"delta":0} for key in report.ANCHORS},
                    paint={"config-review":[[255,122,61],[28,29,32]],"config-actions":[[28,29,32]]*2})
        with self.assertRaisesRegex(ValueError,"config-review fill"):
            report.check_salty(case)
        case["paint"]["config-review"][1] = [255,122,61]
        report.check_salty(case)

    def test_missing_controls_and_blank_icons_fail(self):
        case = dict(scene="reply", path="test", icons=[], anchors={})
        with self.assertRaises(ValueError):
            report.check_salty(case)
        case["anchors"] = {key: {"delta": 0} for key in report.ANCHORS}
        report.check_salty(case)
        case["icons"] = [{"name": "up", "blank": True}]
        with self.assertRaises(ValueError):
            report.check_salty(case)
        case["icons"] = []
        case["anchors"]["salty-submit"]["delta"] = .5
        with self.assertRaises(ValueError):
            report.check_salty(case)

    def test_composer_requires_the_popover_and_stable_field_height(self):
        case = dict(scene="permissions", path="test", icons=[], anchors={key: {"delta": 0} for key in report.ANCHORS})
        report.check_composer(case)
        case["anchors"]["chat-input"]["delta"] = 1
        with self.assertRaisesRegex(ValueError, "chat-input"):
            report.check_composer(case)
        case["anchors"]["chat-input"]["delta"] = 0
        del case["anchors"]["composer-menu"]
        with self.assertRaisesRegex(ValueError, "composer-menu"):
            report.check_composer(case)

    def test_activity_labels_must_be_visible(self):
        case = dict(scene="activity",path="test",icons=[],lines=[dict(delta=0)]*5,
                    anchors={key: {"delta": 0} for key in report.ANCHORS})
        report.check_salty(case)
        case["lines"][2] = dict(delta=14)
        with self.assertRaisesRegex(ValueError, "activity label"):
            report.check_salty(case)

    def test_zoom_uses_the_whole_window(self):
        ref = dict(width=1000, height=680, anchors={"panel":[640,52,360,628],"zoom-image":[260,140,480,400]})
        self.assertEqual(report.screen_box("image", ref), (0, 0, 1000, 680))

    def test_project_checks_controls_and_text_after_layout(self):
        case = dict(scene="history", path="test", icons=[], lines=[], anchors={key: {"delta": 0} for key in report.ANCHORS})
        with self.assertRaisesRegex(ValueError, "missing text"):
            report.check_project(case)
        ref = dict(anchors={}, nodes=[dict(box=[0,0,100,20], text=[{"value":"Title"}], visible=True,
            attrs={"class":"gs"}, style={"lineHeight":"20px"})])
        reference = Image.new("RGB", (100,20), "black")
        reference.putpixel((85,10), (240,240,240))
        case["lines"] = report.text_extents(reference, reference, ref, 1)
        report.check_project(case)
        clipped = Image.new("RGB", (100,20), "black")
        clipped.putpixel((15,10), (240,240,240))
        case["lines"] = report.text_extents(reference, clipped, ref, 1)
        with self.assertRaisesRegex(ValueError, "commit subject"):
            report.check_project(case)
        case["scene"] = "svg"
        case["lines"] = []
        del case["anchors"]["view-source"]
        with self.assertRaisesRegex(ValueError, "view-source"):
            report.check_project(case)
        case["scene"] = "clean"
        case["anchors"]["git-menu"]["delta"] = 8
        with self.assertRaisesRegex(ValueError, "git-menu"):
            report.check_project(case)

    def test_nonpath_icons_use_the_same_svg_geometry(self):
        svg = '<svg><rect height="10" width="10" x="7" y="7" rx="1.5"></rect></svg>'
        self.assertEqual(report.icon_names()[report.artwork(svg)], "stop")


if __name__ == "__main__":
    unittest.main()
