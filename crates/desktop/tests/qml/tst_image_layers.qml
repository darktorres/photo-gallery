// ImageLayers' retry: a picture that failed while its drive was away is asked for again, and the bindings of the fitted picture and
// of the original survive it, so the viewer shows what comes next (a binding assigned over by hand would be gone for good). Run by
// `just qmltest`.
import QtQuick
import QtTest
import pg.gallery.view

TestCase {
    id: tc
    name: "ImageLayers"
    // Items created under a non-visible TestCase are not visible (see tst_wheellistview).
    visible: true
    when: windowShown
    width: 300
    height: 200

    // A signal spy, made per test by its target and signal name.
    Component {
        id: spyC
        SignalSpy {}
    }

    Component {
        id: layersC
        ImageLayers {
            viewport: Viewport {}
            fitSource: "image://full/a/100x100"
            fullUrl: "image://full/a-full"
            showing: true
            key: "a"
            still: true
            zoomable: false
            loupe: false
            videoStarted: false
            dpr: 1
        }
    }

    function test_a_retry_keeps_the_fitted_picture_bound_to_its_source() {
        const layers = createTemporaryObject(layersC, tc);
        verify(layers !== null);
        tryCompare(layers.fitImage, "status", Image.Ready);
        layers.retry();
        tryCompare(layers.fitImage, "status", Image.Ready);
        // The binding survived the retry: a new fitted source reaches the picture.
        layers.fitSource = "image://full/b/100x100";
        compare(layers.fitImage.source, "image://full/b/100x100");
    }

    function test_a_retry_asks_for_a_failed_picture_again() {
        // The broken URL is one the host's provider answers with no image: its warning is what the test is about. It is asked
        // twice (the first time, then again on the retry), and each ignoreWarning covers one of them.
        ignoreWarning(/Failed to get image from provider/);
        ignoreWarning(/Failed to get image from provider/);
        const layers = createTemporaryObject(layersC, tc, {
            fitSource: "image://full/broken/100x100"
        });
        verify(layers !== null);
        tryCompare(layers.fitImage, "status", Image.Error);
        const statuses = createTemporaryObject(spyC, tc, {
            target: layers.fitImage,
            signalName: "statusChanged"
        });
        layers.retry();
        tryVerify(() => statuses.count > 0, 5000, "the picture is asked again");
        tryCompare(layers.fitImage, "status", Image.Error);
    }

    // The drive came back after a failed picture: the retry asks for it again, and the next step (a neighbour's fitted picture)
    // shows, because the fitted picture's binding survived the retry.
    function test_a_neighbour_step_after_a_retry_shows_its_picture() {
        // The broken URL is one the host's provider answers with no image: its warning is what the test is about.
        ignoreWarning(/Failed to get image from provider/);
        const layers = createTemporaryObject(layersC, tc, {
            fitSource: "image://full/broken/100x100"
        });
        verify(layers !== null);
        tryCompare(layers.fitImage, "status", Image.Error);
        layers.retry();
        layers.fitSource = "image://full/b/100x100";
        tryCompare(layers.fitImage, "status", Image.Ready);
        compare(String(layers.fitImage.source), "image://full/b/100x100");
    }

    // The original's binding survives a retry too: the next original shown is the one asked for.
    function test_a_retry_keeps_the_original_bound() {
        const layers = createTemporaryObject(layersC, tc);
        verify(layers !== null);
        layers.viewport.pixels = true;
        compare(layers.wantedFull, "image://full/a-full");
        layers.retry();
        layers.fullUrl = "image://full/c-full";
        compare(layers.wantedFull, "image://full/c-full");
        compare(String(layers.fullSource), "image://full/c-full");
    }

    // A retry renders the part of the image again (the region is dropped and asked for: its view's signal is raised).
    function test_a_retry_asks_for_the_region_again() {
        const layers = createTemporaryObject(layersC, tc);
        verify(layers !== null);
        const due = createTemporaryObject(spyC, tc, {
            target: layers,
            signalName: "regionDue"
        });
        layers.retry();
        compare(due.count, 1);
    }
}
