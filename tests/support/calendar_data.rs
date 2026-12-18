use std::fmt::Write;

fn attendees(count: usize) -> String {
    let mut result = String::new();
    for person in 0..count {
        if person > 0 {
            result.push(',');
        }
        write!(
            result,
            r#"{{"type":"required","status":{{"response":"accepted","time":"2028-02-01T08:00:00Z"}},"emailAddress":{{"name":"Synthetic Person {person}","address":"person{person}@contoso.example"}}}}"#
        )
        .unwrap();
    }
    result
}

fn times(index: usize) -> (String, String) {
    let day = 28 + index / 12;
    let (month, day) = if day > 29 { (3, day - 29) } else { (2, day) };
    let hour = 8 + index % 12;
    (
        format!("2028-{month:02}-{day:02}T{hour:02}:00:00"),
        format!("2028-{month:02}-{day:02}T{hour:02}:30:00"),
    )
}

/// A synthetic delta event with either a small or a long body and attendees.
pub fn delta_event(index: usize, html: bool, busy: bool) -> String {
    let (start, end) = times(index);
    let attendees = attendees(if busy { 20 } else { 3 });
    let repeats = if busy { 40 } else { 2 };
    let body = if html {
        format!(
            r#"{{"contentType":"html","content":"<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\"><style>{}</style></head><body><div>{}</div></body></html>"}}"#,
            "p.MsoNormal{margin:0cm;font-size:11.0pt;font-family:Aptos,sans-serif;} ".repeat(30),
            "<p class='MsoNormal'><span style='font-size:10.5pt;color:#242424'>Synthetic agenda line with a long description.</span></p>".repeat(repeats)
        )
    } else {
        format!(
            r#"{{"contentType":"text","content":"{}"}}"#,
            "Synthetic agenda line with a long description.\\r\\n".repeat(repeats)
        )
    };
    format!(
        r##"{{"@odata.type":"#microsoft.graph.event","@odata.etag":"W/\"synthetic-etag-{index}\"","id":"AAMkSynthetic{index:0>120}","createdDateTime":"2028-02-01T08:00:00Z","lastModifiedDateTime":"2028-02-01T08:00:00Z","changeKey":"synthetic-change-key-{index}","categories":[],"transactionId":null,"originalStartTimeZone":"Synthetic Local Time","originalEndTimeZone":"Synthetic Local Time","iCalUId":"040000008200E00074C5B7101A82E008{index:0>60}","reminderMinutesBeforeStart":15,"isReminderOn":true,"hasAttachments":false,"subject":"Synthetic busy meeting {index}","bodyPreview":"{}","importance":"normal","sensitivity":"normal","isAllDay":false,"isCancelled":false,"isOrganizer":false,"responseRequested":true,"seriesMasterId":null,"showAs":"busy","type":"singleInstance","webLink":"https://outlook.office365.com/owa/?itemid=AAMkSynthetic{index}&exvsurl=1&path=/calendar/item","onlineMeetingUrl":null,"isOnlineMeeting":true,"onlineMeetingProvider":"teamsForBusiness","allowNewTimeProposals":true,"isDraft":false,"hideAttendees":false,"responseStatus":{{"response":"accepted","time":"2028-02-01T08:00:00Z"}},"body":{body},"start":{{"dateTime":"{start}.0000000","timeZone":"UTC"}},"end":{{"dateTime":"{end}.0000000","timeZone":"UTC"}},"location":{{"displayName":"Synthetic Room","locationType":"default","uniqueIdType":"unknown","address":{{}},"coordinates":{{}}}},"locations":[{{"displayName":"Synthetic Room","locationType":"default","uniqueIdType":"unknown","address":{{}},"coordinates":{{}}}}],"recurrence":null,"attendees":[{attendees}],"organizer":{{"emailAddress":{{"name":"Synthetic Organizer","address":"organizer@contoso.example"}}}},"onlineMeeting":{{"joinUrl":"https://teams.microsoft.com/l/meetup-join/synthetic-{index}"}}}}"##,
        "Synthetic agenda line with a long description. ".repeat(5),
    )
}

/// A synthetic calendarView event with only the fields in the `$select`.
pub fn selected_event(index: usize, people: usize) -> String {
    let (start, end) = times(index);
    let attendees = attendees(people);
    format!(
        r#"{{"id":"synthetic-{index}","subject":"Synthetic busy meeting {index}","start":{{"dateTime":"{start}.0000000","timeZone":"UTC"}},"end":{{"dateTime":"{end}.0000000","timeZone":"UTC"}},"isAllDay":false,"isCancelled":false,"showAs":"busy","location":{{"displayName":"Synthetic Room","locationType":"default","uniqueIdType":"unknown","address":{{}},"coordinates":{{}}}},"onlineMeeting":{{"joinUrl":"https://teams.microsoft.com/l/meetup-join/synthetic-{index}"}},"onlineMeetingProvider":"teamsForBusiness","webLink":"https://outlook.office365.com/owa/?itemid=AAMkSynthetic{index}&exvsurl=1&path=/calendar/item","organizer":{{"emailAddress":{{"name":"Synthetic Organizer","address":"organizer@contoso.example"}}}},"type":"singleInstance","attendees":[{attendees}],"iCalUId":"040000008200E00074C5B7101A82E008{index:0>60}"}}"#
    )
}
