// Project-wide usings. Everything in the app lives in the single `Winshot`
// namespace (the Swift module equivalent), so ported types can reference each
// other exactly like they did in macshot.
global using System.IO;
global using System.Windows;
global using System.Windows.Media;
global using System.Windows.Media.Imaging;
global using System.Windows.Input;
global using System.Windows.Threading;
global using System.Text.Json;
global using System.Text.Json.Nodes;
global using static Winshot.Localization;

// Disambiguation for names that exist in several imported namespaces.
global using Point = System.Windows.Point;
global using Size = System.Windows.Size;
global using Rect = System.Windows.Rect;
global using Color = System.Windows.Media.Color;
global using Brush = System.Windows.Media.Brush;
global using Pen = System.Windows.Media.Pen;
global using FontFamily = System.Windows.Media.FontFamily;
global using Timer = System.Threading.Timer;
global using Path = System.IO.Path;
global using Application = System.Windows.Application;
global using Clipboard = System.Windows.Clipboard;
global using DataFormats = System.Windows.DataFormats;
global using MessageBox = System.Windows.MessageBox;
global using Cursor = System.Windows.Input.Cursor;
global using Cursors = System.Windows.Input.Cursors;
global using KeyEventArgs = System.Windows.Input.KeyEventArgs;
global using MouseEventArgs = System.Windows.Input.MouseEventArgs;
global using HorizontalAlignment = System.Windows.HorizontalAlignment;
global using VerticalAlignment = System.Windows.VerticalAlignment;
