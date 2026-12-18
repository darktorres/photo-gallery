// A video or an animation, fitted to the window and turned by the catalog's turns (Qt's players show the file as
// stored). Videos play with Qt Multimedia on our FFmpeg; animated GIF, APNG and WebP with our AnimationPlayer
// (src/animation.rs), into the same VideoOutput. The transport (VideoTransport) is over it, for videos. The root
// (Viewer.qml) keeps the state and the signals; this reports the players' frames, sources and errors back to it.
pragma ComponentBehavior: Bound

import QtMultimedia
import QtQuick
import pg.gallery
import pg.gallery.media
import pg.gallery.view

Item {
    id: media

    // Whether the turns swap the picture's width and height (the Viewport's swapsAxes, called by the viewer).
    required property bool swapsAxes
    required property int kind
    required property bool still
    required property bool zen
    required property bool playsVideo
    required property bool playsAnimation
    required property int fw
    required property int fh
    required property int playerTurns
    // Whether the frames are mirrored left-right before the turns (an animation's EXIF orientation, see TurnedVideoOutput).
    required property bool playerMirrored
    // Each change asks for a play or pause (Viewer.playRequests counts them).
    required property int playRequests
    onPlayRequestsChanged: togglePlay()
    // Each change seeks the video by `seekBy` ms (Viewer.seekRequests counts them, Viewer.seek sets the step).
    required property int seekRequests
    required property real seekBy
    onSeekRequestsChanged: seekRelative(seekBy)

    // Seeks the video shown by `ms`, within it: a video only, as the keys say (J and L). A player that cannot seek does nothing.
    function seekRelative(ms: real) {
        if (!media.playsVideo || !player.seekable)
            return;
        player.position = Math.max(0, Math.min(player.duration, player.position + ms));
    }
    // Each change makes the picture be read again, when its drive came back (Viewer.recoveries counts them).
    property int recoveries: 0
    onRecoveriesChanged: recover()
    // The file (its catalog id): a video plays it as a device (VideoSource), an animation is read by AnimationPlayer.
    required property real fileId
    required property bool muted
    required property real volume
    // The height of the rating bar, which the transport sits above.
    required property real barHeight

    readonly property real playScale: fw > 0 && fh > 0 ? Math.min(width / fw, height / fh) : 0

    // From the players: a frame was drawn; the source changed (the poster comes back); the player's error.
    signal frameDrawn
    signal sourceSwitched
    signal playerFailed(string text)
    // The transport asks: play or pause, mute, the volume.
    signal playRequested
    signal muteRequested
    signal volumeRequested(real value)

    // Play or pause the video or animation shown.
    function togglePlay() {
        if (kind === GalleryModel.Animated)
            animPlayer.playing = !animPlayer.playing;
        else if (player.playbackState === MediaPlayer.PlayingState)
            player.pause();
        else
            player.play();
    }

    // The words for a player's error, by its kind (AnimationPlayer.playerErrorKind, from C++): 0 none, 1 the file couldn't
    // be opened, 2 its format isn't supported, 3 any other playback failure. Never the backend's English text.
    function failureText(kind: int): string {
        if (kind === 0)
            return "";
        if (kind === 1)
            return words.text("ui-player-error-open");
        if (kind === 2)
            return words.text("ui-player-error-format");
        return words.text("ui-player-error-playback");
    }

    // The video's file, played as a device (src/video_source.rs): it is opened when the video is shown and stopped when
    // it isn't. The player's own source is only what the device sets.
    function openVideo() {
        if (media.playsVideo)
            video.play(media.fileId);
        else
            video.stop();
    }
    onPlaysVideoChanged: openVideo()
    onFileIdChanged: openVideo()
    Component.onCompleted: openVideo()

    // The shown file's drive came back: a video is opened again, and an animation started again (its file is read when it
    // starts, and a read that failed while the drive was away is not tried again by itself).
    function recover() {
        if (media.playsVideo)
            media.openVideo();
        if (media.playsAnimation)
            animPlayer.restart();
    }

    // Fitted (up or down), turned by the catalog's turns. Before the import the size isn't known (fw and fh are 0, and
    // so is playScale): the picture then takes the whole view, and the VideoOutput's PreserveAspectFit fits the frame.
    Item {
        objectName: "videoBox"
        visible: !media.still
        width: media.playScale > 0 ? media.fw * media.playScale : media.width
        height: media.playScale > 0 ? media.fh * media.playScale : media.height
        anchors.centerIn: parent
        TurnedVideoOutput {
            id: videoOut
            objectName: "turnedOutput"
            anchors.fill: parent
            swapsAxes: media.swapsAxes
            turns: media.playerTurns
            mirrored: media.playerMirrored
        }
    }

    Words {
        id: words
    }

    MediaPlayer {
        id: player
        videoOutput: videoOut.output
        audioOutput: AudioOutput {
            muted: media.muted
            volume: media.volume
        }
        loops: MediaPlayer.Infinite
        onSourceChanged: {
            media.sourceSwitched();
            if (media.playsVideo)
                play();
        }
        // The window words a failure by its kind (open, format, or playback), never the backend's English text. The kind is
        // read from C++ (the enum itself is not compared in QML: this build's QML compiler cannot compile that).
        onErrorChanged: media.playerFailed(media.failureText(animPlayer.playerErrorKind(player)))
    }

    VideoSource {
        id: video
        Component.onCompleted: attach(player)
    }

    AnimationPlayer {
        id: animPlayer
        objectName: "mediaAnimation"
        fileId: media.playsAnimation ? media.fileId : 0
        onFileIdChanged: media.sourceSwitched()
        // An animation that could not be read or decoded says why in its playerError, as a video's player does (the Hud
        // shows it); "" when it plays on.
        onPlayerErrorChanged: media.playerFailed(playerError)
        Component.onCompleted: setSink(videoOut.videoSink)
    }

    // The first frame: the poster stays until then.
    Connections {
        target: videoOut.videoSink
        function onVideoFrameChanged() {
            media.frameDrawn();
        }
    }

    VideoTransport {
        playing: player.playbackState === MediaPlayer.PlayingState
        position: player.position
        duration: player.duration
        seekable: player.seekable
        onSeekRequested: ms => player.position = ms
        showTransport: media.kind === GalleryModel.Video && !media.zen
        barHeight: media.barHeight
        muted: media.muted
        volume: media.volume
        onPlayRequested: media.playRequested()
        onMuteRequested: media.muteRequested()
        onVolumeRequested: value => media.volumeRequested(value)
    }
}
