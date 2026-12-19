// The frame of a panel or a dialog: a title with the panel's own buttons beside it, the body, and a footer. The pane's one
// child is the layout, so its implicit size is the content's, and the pane itself stops the clicks that miss the controls.
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Fusion
import QtQuick.Layouts

Pane {
    id: frame
    property string title: ""
    default property alias body: bodyColumn.data
    property alias actions: actionRow.data
    property alias footer: footerRow.data
    property alias bodySpacing: bodyColumn.spacing
    padding: Theme.panelPadding
    background: PanelFill {}
    contentItem: ColumnLayout {
        spacing: 12
        RowLayout {
            visible: frame.title !== "" || actionRow.children.length > 0
            Layout.fillWidth: true
            spacing: 8
            Label {
                text: frame.title
                textFormat: Text.PlainText
                font.pixelSize: Theme.titleText
                font.bold: true
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
                Layout.fillWidth: true
            }
            RowLayout {
                id: actionRow
                spacing: 8
            }
        }
        ColumnLayout {
            id: bodyColumn
            spacing: 12
            Layout.fillWidth: true
            Layout.fillHeight: true
        }
        RowLayout {
            id: footerRow
            visible: footerRow.children.length > 0
            spacing: 8
            Layout.fillWidth: true
        }
    }
}
