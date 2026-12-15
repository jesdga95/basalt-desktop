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
            self.assertIn(scene[0], keys)

    def test_colors_and_dimensions(self):
        a = Image.new("RGB", (2, 1), "red")
        b = a.copy()
        b.putpixel((1, 0), (0, 0, 255))
        self.assertEqual(report.pixel_delta(a, b)[1], 50)
        with self.assertRaises(ValueError):
            report.pixel_delta(a, b.resize((1, 1)))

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

    def test_nonpath_icons_use_the_same_svg_geometry(self):
        svg = '<svg><rect height="10" width="10" x="7" y="7" rx="1.5"></rect></svg>'
        self.assertEqual(report.icon_names()[report.artwork(svg)], "stop")


if __name__ == "__main__":
    unittest.main()
